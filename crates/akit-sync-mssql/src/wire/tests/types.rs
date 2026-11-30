//! Types and values: fit's `TestUUIDAndCollation`, `TestTypeNames`, `TestTypeInfoMore`,
//! `TestValueBounds`, `TestVariants`, `TestEncodeRefusals`, and the round trip of
//! `TestTypesRoundTrip` at the codec.

use super::super::types::{decode_chars, encode_chars};
use super::super::value::{convert, to_int, to_scaled, variant};
use super::*;

#[test]
fn uuid_and_collation() {
    let u = Uuid::parse("6f9619ff8b86d011b42d00c04fc964ff").unwrap();
    assert_eq!(u.to_string(), "6F9619FF-8B86-D011-B42D-00C04FC964FF");
    for s in ["x", &"g".repeat(32)] {
        assert!(Uuid::parse(s).is_err(), "{s}");
    }
    for (coll, cp) in [
        ([0x09, 0x04, 0xd0, 0x04, 0], 65001),
        ([0x09, 0x04, 0xd0, 0x00, 52], 1252),
        ([0x09, 0x04, 0xd0, 0x00, 30], 0),
        ([0x09, 0x04, 0xd0, 0x00, 0], 1252),
        ([0x04, 0x08, 0xd0, 0x00, 0], 0),
    ] {
        assert_eq!(Collation(coll).code_page(), cp, "{coll:x?}");
    }
    assert_eq!(Collation([0x09, 0x04, 0xd0, 0, 0]).lcid(), 0x409);
    let chinese = Collation([0x04, 0x08, 0xd0, 0x00, 0]);
    assert_eq!(
        decode_chars(chinese, &[0xc4, 0xe3]),
        Value::Bytes(vec![0xc4, 0xe3])
    );
    assert_eq!(
        decode_chars(chinese, b"ascii"),
        Value::String("ascii".into())
    );
    let latin = Collation([0x09, 0x04, 0xd0, 0x00, 52]);
    assert!(encode_chars(latin, "日").is_err());
    assert!(encode_chars(chinese, "é").is_err());
    assert_eq!(encode_chars(chinese, "ok").unwrap(), b"ok");
    // Code page 1252 both ways, its 0x80 to 0x9f included.
    let b = encode_chars(latin, "€ŠÿA").unwrap();
    assert_eq!(b, [0x80, 0x8a, 0xff, b'A']);
    assert_eq!(decode_chars(latin, &b), Value::String("€ŠÿA".into()));
    // A UTF-8 collation's bytes that are not UTF-8 stay bytes.
    let utf = Collation([0x09, 0x04, 0xd0, 0x04, 0]);
    assert_eq!(
        decode_chars(utf, &[0xff, 0xfe]),
        Value::Bytes(vec![0xff, 0xfe])
    );
    assert_eq!(encode_chars(utf, "日").unwrap(), "日".as_bytes());
    let c = Column {
        flags: 0x31,
        ..Column::default()
    };
    assert!(c.nullable() && c.identity() && c.computed());
}

#[test]
fn type_names() {
    for (decl, name) in [
        ("bit", "bit"),
        ("tinyint", "tinyint"),
        ("smallint", "smallint"),
        ("int", "int"),
        ("bigint", "bigint"),
        ("real", "real"),
        ("float", "float"),
        ("money", "money"),
        ("smallmoney", "smallmoney"),
        ("datetime", "datetime"),
        ("smalldatetime", "smalldatetime"),
        ("date", "date"),
        ("uniqueidentifier", "uniqueidentifier"),
        ("xml", "xml"),
        ("decimal", "decimal(18,0)"),
        ("numeric(10, 3)", "numeric(10,3)"),
        ("time(3)", "time(3)"),
        ("datetime2", "datetime2(7)"),
        ("datetimeoffset(0)", "datetimeoffset(0)"),
        ("char(10)", "char(10)"),
        ("VARCHAR(MAX)", "varchar(max)"),
        ("binary", "binary(1)"),
        ("varbinary(20)", "varbinary(20)"),
        ("nchar(5)", "nchar(5)"),
        ("nvarchar(max)", "nvarchar(max)"),
    ] {
        let c = parse_type(decl, Collation::default()).unwrap();
        assert_eq!(c.type_name(), name, "{decl}");
    }
    for bad in [
        "int(3)",
        "decimal(40)",
        "decimal(5,6)",
        "varchar(9000)",
        "char(max)",
        "time(8)",
        "nvarchar(4001)",
        "geography",
        "varchar(1",
        "decimal(1,2,3)",
        "time(1,2)",
        "char(1,2)",
    ] {
        assert!(parse_type(bad, Collation::default()).is_err(), "{bad}");
    }
    let with = |ty: u8, size: i64, p: u8, s: u8| Column {
        precision: p,
        scale: s,
        ..Column::new(ty, size)
    };
    for (c, name) in [
        (Column::new(TYPE_INT1, 0), "tinyint"),
        (Column::new(TYPE_BIT, 0), "bit"),
        (Column::new(TYPE_INT2, 0), "smallint"),
        (Column::new(TYPE_INT4, 0), "int"),
        (Column::new(TYPE_INT8, 0), "bigint"),
        (Column::new(TYPE_FLOAT4, 0), "real"),
        (Column::new(TYPE_FLOAT8, 0), "float"),
        (Column::new(TYPE_FLOATN, 4), "real"),
        (Column::new(TYPE_MONEY, 0), "money"),
        (Column::new(TYPE_MONEY4, 0), "smallmoney"),
        (Column::new(TYPE_MONEYN, 4), "smallmoney"),
        (Column::new(TYPE_DATETIME, 0), "datetime"),
        (Column::new(TYPE_DATETIME4, 0), "smalldatetime"),
        (Column::new(TYPE_DATETIMEN, 4), "smalldatetime"),
        (with(TYPE_DECIMAL, 0, 5, 1), "decimal(5,1)"),
        (with(TYPE_NUMERIC, 0, 5, 0), "numeric(5,0)"),
        (Column::new(TYPE_CHAR, 3), "char(3)"),
        (Column::new(TYPE_VARCHAR, 3), "varchar(3)"),
        (Column::new(TYPE_BINARY, 2), "binary(2)"),
        (Column::new(TYPE_VARBINARY, 2), "varbinary(2)"),
        (Column::new(TYPE_NTEXT, 0), "ntext"),
        (Column::new(TYPE_IMAGE, 0), "image"),
        (Column::new(TYPE_VARIANT, 0), "sql_variant"),
        (
            Column {
                udt_name: "geography".into(),
                ..Column::new(TYPE_UDT, -1)
            },
            "geography",
        ),
        (Column::new(0x99, 0), "type 0x99"),
        (Column::new(TYPE_NCHAR, 0), "nchar(1)"),
        (
            Column {
                user_type: 0x50,
                ..Column::new(TYPE_BIGBINARY, 8)
            },
            "timestamp",
        ),
    ] {
        assert_eq!(c.type_name(), name, "{:x}", c.ty);
    }
}

#[test]
fn type_info_more() {
    // xml with a schema collection, a CLR type, the legacy types, a sql_variant and an unknown
    // type.
    let mut xml = vec![TYPE_XML, 1];
    append_b_varchar(&mut xml, "db");
    append_b_varchar(&mut xml, "dbo");
    append_us_varchar(&mut xml, "coll");
    let c = read_type_info(&mut reader(&xml), true).unwrap();
    assert_eq!(c.size, -1);
    for b in [&[TYPE_VARCHAR, 10][..], &[TYPE_VARIANT, 0x10, 0x1f, 0, 0]] {
        read_type_info(&mut reader(b), false).unwrap();
    }
    assert!(matches!(
        read_type_info(&mut reader(&[0x99]), false),
        Err(Error::Malformed(_))
    ));
    assert!(matches!(
        read_type_info(&mut reader(&[TYPE_TIMEN, 9]), false),
        Err(Error::Malformed(_))
    ));
    // Every prefix of a type and value needs more.
    let (mut cols, mut ins, _) = all_types();
    cols.push(Column {
        scale: 1,
        ..Column::new(TYPE_TIMEN, 3)
    });
    ins.push(Value::Duration(1_000_000_000));
    cols.push(Column::new(TYPE_DATETIMEN, 4));
    ins.push(Value::DateTime(clock::at(2000, 1, 1, 23, 59, 45, 0, 0)));
    cols.push(Column::new(TYPE_MONEYN, 4));
    ins.push(Value::Int(1));
    for (c, v) in cols.iter().zip(&ins) {
        let mut val = Vec::new();
        if append_value(&mut val, c, v).is_err() {
            continue;
        }
        let mut full = Vec::new();
        append_type_info(&mut full, c, true);
        full.extend_from_slice(&val);
        // The whole reads.
        read_typed(&full, 1 << 30).unwrap();
        full.truncate(600);
        for n in 0..full.len() {
            match read_typed(&full[..n], 1 << 30) {
                Err(Error::NeedMore { need }) => {
                    assert!(need > n, "{}: need {need} at {n}", c.type_name());
                }
                other => panic!("{}: a prefix of {n} bytes: {other:?}", c.type_name()),
            }
        }
    }
    // xml with a schema, cut short.
    for n in 0..xml.len() {
        assert!(matches!(
            read_type_info(&mut reader(&xml[..n]), false),
            Err(Error::NeedMore { .. })
        ));
    }
}

#[test]
fn types_both_ways() {
    let (cols, ins, outs) = all_types();
    for ((c, v), w) in cols.iter().zip(&ins).zip(&outs) {
        let mut b = Vec::new();
        match append_value(&mut b, c, v) {
            Ok(()) => {
                let got = read_value(&mut reader(&b), c, 1 << 30).unwrap();
                assert_eq!(&got, w, "{} ({})", c.name, c.type_name());
            }
            // time(3) of 25 hours.
            Err(e) => assert_eq!(*w, Value::Null, "{}: {e}", c.type_name()),
        }
    }
}

#[test]
fn value_bounds() {
    let text = Column::new(TYPE_TEXT, i64::from(i32::MAX));
    let mut b = Vec::new();
    append_value(&mut b, &text, &Value::String("0123456789".into())).unwrap();
    assert!(matches!(
        read_value(&mut reader(&b), &text, 5),
        Err(Error::TooLarge(_))
    ));
    let v = [0x20, 0, 0, 0];
    assert!(matches!(
        read_value(&mut reader(&v), &Column::new(TYPE_VARIANT, 0), 5),
        Err(Error::TooLarge(_))
    ));
    let plp = Column::new(TYPE_NVARCHAR, -1);
    let known = 100u64.to_le_bytes();
    assert!(matches!(
        read_value(&mut reader(&known), &plp, 50),
        Err(Error::TooLarge(_))
    ));
    let mut b = Vec::new();
    append_value(&mut b, &plp, &Value::String("x".repeat(100))).unwrap();
    assert!(matches!(
        read_value(&mut reader(&b), &plp, 50),
        Err(Error::TooLarge(_))
    ));
    // A PLP of a known length, and one in two chunks.
    let mut k = 2u64.to_le_bytes().to_vec();
    k.extend_from_slice(&2u32.to_le_bytes());
    k.extend_from_slice(&[b'a', 0, 0, 0, 0, 0]);
    assert_eq!(
        read_value(&mut reader(&k), &plp, 50).unwrap(),
        Value::String("a".into())
    );
    let mut k = u64::MAX.wrapping_sub(1).to_le_bytes().to_vec();
    for part in [&[b'a', 0][..], &[b'b', 0]] {
        k.extend_from_slice(&2u32.to_le_bytes());
        k.extend_from_slice(part);
    }
    k.extend_from_slice(&0u32.to_le_bytes());
    assert_eq!(
        read_value(&mut reader(&k), &plp, 50).unwrap(),
        Value::String("ab".into())
    );
    // Values of the wrong length.
    let nineteen: Vec<u8> = (1..=19).collect();
    for ty in [
        TYPE_INTN,
        TYPE_BITN,
        TYPE_FLOATN,
        TYPE_MONEYN,
        TYPE_DECIMALN,
        TYPE_DATETIMEN,
        TYPE_DATEN,
        TYPE_TIMEN,
        TYPE_DATETIME2N,
        TYPE_DATETIMEOFFSET,
        TYPE_GUID,
        TYPE_NVARCHAR,
    ] {
        let c = Column::new(ty, 0);
        assert!(
            convert(&c, &nineteen).is_err(),
            "{} of 19 bytes",
            c.type_name()
        );
    }
    assert_eq!(
        convert(&Column::new(TYPE_NULL, 0), &[]).unwrap(),
        Value::Null
    );
    assert!(convert(&Column::new(0x99, 0), &[1]).is_err());
}

#[test]
fn variants() {
    let mk = |base: u8, props: &[u8], val: &[u8]| {
        let mut b = vec![base, props.len() as u8];
        b.extend_from_slice(props);
        b.extend_from_slice(val);
        b
    };
    let coll = [0x09, 0x04, 0xd0, 0x00, 0x34];
    let mut vc = vec![10, 0];
    vc.extend_from_slice(&coll);
    for (b, want) in [
        (mk(TYPE_INT4, &[], &[7, 0, 0, 0]), Value::Int(7)),
        (
            mk(TYPE_DECIMALN, &[5, 2], &[1, 0x39, 0x30, 0, 0]),
            Value::Decimal("123.45".into()),
        ),
        (
            mk(TYPE_DATETIME2N, &[0], &[1, 0, 0, 0, 0, 0]),
            Value::DateTime(clock::at(1, 1, 1, 0, 0, 1, 0, 0)),
        ),
        (mk(TYPE_BIGVARCHAR, &vc, b"ab"), Value::String("ab".into())),
        (mk(TYPE_BIGVARBINARY, &[10, 0], &[1]), Value::Bytes(vec![1])),
    ] {
        assert_eq!(variant(&b).unwrap(), want, "{b:x?}");
    }
    for bad in [
        vec![1],
        vec![TYPE_INT4, 3, 0],
        mk(TYPE_DECIMALN, &[5], &[]),
        mk(TYPE_TIMEN, &[], &[]),
        mk(TYPE_NVARCHAR, &[1], &[]),
        mk(TYPE_INT4, &[], &[1]),
        // A time scale past 7, which fit would index its powers of ten by.
        mk(TYPE_TIMEN, &[200], &[0, 0, 0, 0, 0]),
    ] {
        assert!(variant(&bad).is_err(), "{bad:x?}");
    }
    // One read as a column value.
    let mut b = 6u32.to_le_bytes().to_vec();
    b.extend_from_slice(&mk(TYPE_INT4, &[], &[9, 0, 0, 0]));
    let c = Column::new(TYPE_VARIANT, 0);
    assert_eq!(read_value(&mut reader(&b), &c, 100).unwrap(), Value::Int(9));
    assert_eq!(
        read_value(&mut reader(&[0, 0, 0, 0]), &c, 100).unwrap(),
        Value::Null
    );
}

#[test]
fn encode_refusals() {
    let coll = Collation([0x09, 0x04, 0xd0, 0x00, 0x34]);
    let s = |x: &str| Value::String(x.to_owned());
    let t = |y| Value::DateTime(clock::at(y, 1, 1, 0, 0, 0, 0, 0));
    let with = |ty: u8, size: i64, f: &dyn Fn(&mut Column)| {
        let mut c = Column::new(ty, size);
        f(&mut c);
        c
    };
    let none = |_: &mut Column| {};
    let p3 = |c: &mut Column| c.precision = 3;
    let s7 = |c: &mut Column| c.scale = 7;
    let co = |c: &mut Column| c.collation = coll;
    for (c, v) in [
        (with(TYPE_INT4, 4, &none), Value::Null),
        (with(TYPE_VARIANT, 0, &none), Value::Int(1)),
        (with(TYPE_INTN, 1, &none), Value::Int(256)),
        (with(TYPE_INTN, 4, &none), s("1")),
        (with(TYPE_BITN, 1, &none), Value::Int(2)),
        (with(TYPE_FLOATN, 8, &none), s("1")),
        (with(TYPE_MONEYN, 8, &none), s("x")),
        (with(TYPE_MONEYN, 4, &none), Value::F64(1e9)),
        (with(TYPE_MONEYN, 8, &none), s("1e30")),
        (with(TYPE_MONEYN, 8, &none), s("99999999999999999999")),
        (with(TYPE_DECIMALN, 5, &p3), s("1000")),
        (with(TYPE_DECIMALN, 5, &p3), Value::Uuid(Uuid::default())),
        (with(TYPE_DATETIMEN, 8, &none), s("now")),
        (with(TYPE_DATETIMEN, 8, &none), t(1700)),
        (with(TYPE_DATETIMEN, 4, &none), t(2100)),
        (with(TYPE_DATEN, 3, &none), Value::Int(1)),
        (with(TYPE_DATEN, 3, &none), t(0)),
        (with(TYPE_TIMEN, 5, &s7), Value::Int(1)),
        (with(TYPE_TIMEN, 5, &s7), Value::Duration(-1)),
        (with(TYPE_DATETIME2N, 8, &s7), Value::Int(1)),
        (with(TYPE_DATETIMEOFFSET, 10, &s7), Value::Int(1)),
        (with(TYPE_DATETIMEOFFSET, 10, &s7), t(10000)),
        (with(TYPE_GUID, 16, &none), Value::Int(1)),
        (with(TYPE_GUID, 16, &none), s("nope")),
        (with(TYPE_BIGVARCHAR, 10, &co), Value::Int(1)),
        (with(TYPE_BIGVARCHAR, 2, &co), s("toolong")),
        (with(TYPE_NVARCHAR, 10, &none), Value::Int(1)),
        (with(TYPE_NVARCHAR, 10, &none), Value::Bytes(vec![0xff])),
        (with(TYPE_BIGVARBINARY, 10, &none), Value::Int(1)),
        (with(0x99, 0, &none), Value::Int(1)),
    ] {
        let mut b = vec![7];
        assert!(
            append_value(&mut b, &c, &v).is_err(),
            "{} {v:?}",
            c.type_name()
        );
        assert_eq!(b, [7], "nothing appended on an error");
    }
    // Some accepted on the way.
    for (c, v) in [
        (with(TYPE_GUID, 16, &none), Value::Uuid(Uuid([1; 16]))),
        (with(TYPE_BIGVARCHAR, 10, &co), Value::Decimal("1.5".into())),
        (with(TYPE_BIGVARBINARY, 10, &none), s("s")),
        (
            with(TYPE_TIMEN, 5, &s7),
            Value::Duration(24 * 3_600_000_000_000 - 1),
        ),
        (
            with(TYPE_DATETIMEN, 8, &none),
            Value::DateTime(clock::at(2000, 1, 1, 23, 59, 59, 999_000_000, 0)),
        ),
        (
            with(TYPE_DATETIMEN, 4, &none),
            Value::DateTime(clock::at(2000, 1, 1, 23, 59, 45, 0, 0)),
        ),
        (
            with(TYPE_DECIMALN, 13, &|c: &mut Column| {
                (c.precision, c.scale) = (22, 2);
            }),
            Value::Uint(u64::MAX),
        ),
        (
            with(TYPE_DECIMALN, 13, &|c: &mut Column| {
                (c.precision, c.scale) = (20, 2);
            }),
            Value::F32(1.25),
        ),
        (
            with(TYPE_DECIMALN, 13, &|c: &mut Column| {
                (c.precision, c.scale) = (20, 2);
            }),
            s("+1.25"),
        ),
        (with(TYPE_FLOATN, 4, &none), Value::Int(1)),
    ] {
        let mut b = Vec::new();
        append_value(&mut b, &c, &v).unwrap_or_else(|e| panic!("{} {v:?}: {e}", c.type_name()));
    }
    // Their values.
    let mut b = Vec::new();
    let day = with(TYPE_DATETIMEN, 4, &none);
    append_value(
        &mut b,
        &day,
        &Value::DateTime(clock::at(2000, 1, 1, 23, 59, 45, 0, 0)),
    )
    .unwrap();
    assert_eq!(
        read_value(&mut reader(&b), &day, 10).unwrap(),
        Value::DateTime(clock::at(2000, 1, 2, 0, 0, 0, 0, 0))
    );
    let mut b = Vec::new();
    let dt = with(TYPE_DATETIMEN, 8, &none);
    append_value(
        &mut b,
        &dt,
        &Value::DateTime(clock::at(2000, 1, 1, 23, 59, 59, 999_000_000, 0)),
    )
    .unwrap();
    assert_eq!(
        read_value(&mut reader(&b), &dt, 10).unwrap(),
        Value::DateTime(clock::at(2000, 1, 2, 0, 0, 0, 0, 0))
    );
    let big = with(TYPE_DECIMALN, 13, &|c: &mut Column| {
        (c.precision, c.scale) = (22, 2);
    });
    let mut b = Vec::new();
    append_value(&mut b, &big, &Value::Uint(u64::MAX)).unwrap();
    assert_eq!(
        read_value(&mut reader(&b), &big, 10).unwrap(),
        Value::Decimal("18446744073709551615.00".into())
    );
    for v in [
        Value::Int(1),
        Value::Uint(1),
        Value::Bool(true),
        Value::Bool(false),
    ] {
        assert!(to_int(&v).is_some(), "{v:?}");
    }
    assert!(to_int(&Value::Uint(u64::MAX)).is_none());
    assert!(to_scaled(&s(""), 2, 10).is_err());
    assert!(
        to_scaled(&s("-+5"), 0, 10).unwrap() == -5,
        "fit's sign, then plus"
    );
    assert_eq!(to_scaled(&s("-0.004"), 2, 10).unwrap(), 0);
    assert_eq!(
        to_scaled(&s("9.995"), 2, 3),
        Err("9.995 has more than 3 digits".into())
    );
    assert!(query::type_of(&Value::Uint(u64::MAX)).is_err());
    assert_eq!(query::type_of(&Value::Duration(0)).unwrap().ty, TYPE_TIMEN);
    assert_eq!(ucs2_len("a𝄞"), 3);
    assert_eq!(bvarchar(&"x".repeat(300)).len(), 511);
}

/// The reader's own edges: a count of bytes past the address space, and its strings.
#[test]
fn reader_edges() {
    let mut r = reader(&[1, 2]);
    assert_eq!(
        r.take(usize::MAX),
        Err(Error::NeedMore { need: usize::MAX })
    );
    assert_eq!(r.take(3), Err(Error::NeedMore { need: 3 }));
    assert_eq!(r.u16().unwrap(), 0x0201);
    assert!(r.is_empty());
    // An unpaired surrogate decodes to U+FFFD.
    assert_eq!(ucs2_string(&[0x00, 0xd8, b'a', 0]), "\u{fffd}a");
}
