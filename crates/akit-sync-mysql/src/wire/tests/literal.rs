//! fit's `literal_test.go` (but its benchmarks).

use super::super::literal::{append_literal, append_quoted, ascii_safe};
use super::*;

fn lit(v: Param<'_>, no_backslash: bool) -> Result<String, Error> {
    let zone = Zone::fixed("x", 3600);
    let mut b = b"x".to_vec();
    append_literal(&mut b, v, no_backslash, &zone)?;
    Ok(String::from_utf8_lossy(&b[1..]).into_owned())
}

#[test]
fn append_literals() {
    let at = std::time::UNIX_EPOCH + Duration::new(1_794_218_645, 123_456_789); // 2026-11-09 10:04:05 UTC
    let late = std::time::UNIX_EPOCH + Duration::from_secs(1_794_265_200); // 2026-11-09 23:00 UTC
    let raw: &[u8] = &[0, b'x', 0xff, b'\''];
    let cases: Vec<(Param<'_>, &str)> = vec![
        (Param::Null, "NULL"),
        (true.into(), "1"),
        (false.into(), "0"),
        ((-1isize).into(), "-1"),
        ((-8i8).into(), "-8"),
        ((-16i16).into(), "-16"),
        ((-32i32).into(), "-32"),
        (i64::MIN.into(), "-9223372036854775808"),
        (1usize.into(), "1"),
        (8u8.into(), "8"),
        (16u16.into(), "16"),
        (32u32.into(), "32"),
        (u64::MAX.into(), "18446744073709551615"),
        // Floats with an exponent, as DOUBLEs: 0.1 alone would be a DECIMAL.
        (0.1f64.into(), "1e-01"),
        (0.1f32.into(), "1.0000000149011612e-01"),
        ((-1.5e300f64).into(), "-1.5e+300"),
        (0.0f64.into(), "0e+00"),
        ("".into(), "''"),
        (
            "a'b\"c\\d\0e\nf\rg\x1ah".into(),
            r#"'a\'b\"c\\d\0e\nf\rg\Zh'"#,
        ),
        ("中文 ok".into(), "'中文 ok'"),
        (Param::Bytes(br#"{"a":"it's"}"#), r#"'{\"a\":\"it\'s\"}'"#),
        (at.into(), "'2026-11-09 11:04:05.123456'"),
        (late.into(), "'2026-11-10'"),
        (DateTime::default().into(), "'0000-00-00'"),
        (dt(2026, 1, 2, 0, 0, 0, 0).into(), "'2026-01-02'"),
        (dt(2026, 1, 2, 0, 0, 3, 0).into(), "'2026-01-02 00:00:03'"),
        (
            dt(2026, 1, 2, 0, 0, 0, 7).into(),
            "'2026-01-02 00:00:00.000007'",
        ),
        (Param::Time(0), "'00:00:00'"),
        (Param::Time(-hms(26, 3, 4, 5)), "'-26:03:04.000005'"),
        (Param::Time(hms(838, 0, 0, 0)), "'838:00:00'"),
    ];
    for (v, want) in cases {
        assert_eq!(lit(v, false).unwrap(), want, "{v:?}");
    }
    // Bytes that are not UTF-8.
    let zone = Zone::utc();
    let mut b = Vec::new();
    append_literal(&mut b, Param::Bytes(raw), false, &zone).unwrap();
    assert_eq!(b, b"'\\0x\xff\\''");
    // Under NO_BACKSLASH_ESCAPES only the quote is doubled.
    for (v, want) in [
        ("a'b\"c\\d\0e''", "'a''b\"c\\d\0e'''''"),
        ("plain", "'plain'"),
        ("'", "''''"),
        (r"\'", r"'\'''"),
    ] {
        assert_eq!(lit(v.into(), true).unwrap(), want, "{v:?}");
    }
    for v in [
        Param::Double(f64::NAN),
        Param::Double(f64::INFINITY),
        Param::Float(f32::NEG_INFINITY),
    ] {
        assert!(lit(v, false).is_err(), "{v:?}: no error");
    }
}

/// Reads a quoted literal as MySQL's lexer does.
fn unquote(s: &[u8], no_backslash: bool) -> Vec<u8> {
    assert!(
        s.len() >= 2 && s[0] == b'\'' && s[s.len() - 1] == b'\'',
        "not quoted: {s:?}"
    );
    let s = &s[1..s.len() - 1];
    let mut b = Vec::new();
    let mut i = 0;
    while i < s.len() {
        match s[i] {
            b'\'' => {
                assert!(
                    i + 1 < s.len() && s[i + 1] == b'\'',
                    "a lone quote in {s:?}"
                );
                b.push(b'\'');
                i += 1;
            }
            b'\\' if !no_backslash => {
                assert!(i + 1 < s.len(), "a backslash at the end of {s:?}");
                i += 1;
                b.push(match s[i] {
                    b'0' => 0,
                    b'n' => b'\n',
                    b'r' => b'\r',
                    b'Z' => 0x1a,
                    b'b' => 8,
                    b't' => b'\t',
                    c => c,
                });
            }
            c => b.push(c),
        }
        i += 1;
    }
    b
}

/// Any bytes, quoted either way, read back as themselves, and the literal ends at its last
/// byte.
#[test]
fn quoted_reads_back() {
    // A small PCG-like generator, seeded: the same strings every run.
    let mut state: u64 = 0x853c_49e6_748f_ea9b;
    let mut next = |n: usize| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((state >> 33) as usize) % n
    };
    let alphabet = b"ab'\"\\\x00\n\r\x1a\t\x08%_\xe4\xb8\xad\xff";
    for _ in 0..5000 {
        let len = next(24);
        let s: Vec<u8> = (0..len).map(|_| alphabet[next(alphabet.len())]).collect();
        for nb in [false, true] {
            let mut q = Vec::new();
            append_quoted(&mut q, &s, nb);
            assert_eq!(unquote(&q, nb), s, "{s:?} (no backslash {nb}): {q:?}");
        }
    }
}

#[test]
fn ascii_safe_collations() {
    for c in [
        45u8, 46, 224, 247, 255, 33, 83, 192, 223, 5, 8, 47, 94, 11, 65, 63,
    ] {
        assert!(ascii_safe(c), "{c}");
    }
    // gbk, big5, sjis, cp932, gb18030
    for c in [28u8, 87, 1, 84, 13, 95, 248, 249, 24] {
        assert!(!ascii_safe(c), "{c}");
    }
}

/// A fake answering text INSERTs: each statement's rows counted by its `),(` and recorded with
/// its start in `got`; a statement whose first row's first value is -1 is refused.
pub(super) fn insert_fake(
    max_allowed: usize,
    got: Arc<Mutex<Vec<String>>>,
) -> impl FnOnce(&mut Fake) + Send + 'static {
    move |f: &mut Fake| {
        f.login(FAKE_CAPS | CAP_DEPRECATE_EOF);
        loop {
            let (cmd, body) = f.cmd();
            match cmd {
                COM_QUERY => {}
                COM_STMT_PREPARE => {
                    let n = body.iter().filter(|&&c| c == b'?').count();
                    f.prepare_ok(1, n, &[]);
                    continue;
                }
                COM_STMT_EXECUTE => {
                    got.lock().unwrap().push("execute".into());
                    f.ok(1, 0, 0);
                    continue;
                }
                COM_STMT_CLOSE => continue,
                _ => return,
            }
            let q = String::from_utf8_lossy(&body).into_owned();
            let prefix = "INSERT INTO t (a, b) VALUES ";
            if q.starts_with("SELECT @@max_allowed_packet") {
                f.columns(&[col("m", TYPE_LONGLONG)]);
                f.row1(max_allowed.to_string().as_bytes());
                f.end(0);
            } else if q.starts_with("SET sql_mode") {
                f.ok(0, 0, STATUS_AUTOCOMMIT | STATUS_NO_BACKSLASH_ESCAPES);
            } else if q.starts_with("INSERT INTO t (a, b) VALUES (-1,") {
                f.fail(1062, "23000", "Duplicate");
            } else if let Some(rest) = q.strip_prefix(prefix).filter(|r| r.starts_with('(')) {
                if q.len() + 1 > max_allowed {
                    f.error(format!(
                        "a statement of {} bytes, past {max_allowed}",
                        q.len() + 1
                    ));
                }
                let n = q.matches("),(").count() + 1;
                let start: String = rest.chars().take(12).collect();
                let mut g = got.lock().unwrap();
                g.push(format!("{n}:{start}"));
                let k = g.len() as u64;
                drop(g);
                f.ok(n as u64, k, STATUS_AUTOCOMMIT);
            } else {
                return;
            }
        }
    }
}

fn joined(got: &Arc<Mutex<Vec<String>>>) -> String {
    let mut g = got.lock().unwrap();
    let s = g.join(" ");
    g.clear();
    s
}

#[test]
fn insert_rows_text() {
    let got = Arc::new(Mutex::new(Vec::new()));
    let srv = serve(insert_fake(2000, got.clone()));
    let mut c = dial_t(cfg(&srv.addr));
    let none: &[Vec<Param<'_>>] = &[];
    assert_eq!(
        c.insert_rows_text("INSERT", none, "").unwrap(),
        ExecResult::default()
    );
    let head = "INSERT INTO t (a, b) VALUES";
    // 30 rows of about 100 bytes in statements of at most 2,000 - 1,024 bytes: 9 rows each,
    // the tail counted.
    let x = "x".repeat(90);
    let rows: Vec<Vec<Param<'_>>> = (0..30i64).map(|i| vec![i.into(), (&x).into()]).collect();
    let res = c
        .insert_rows_text(head, &rows, "ON DUPLICATE KEY UPDATE b = b")
        .unwrap();
    assert_eq!(
        (res.affected_rows, res.last_insert_id, res.status),
        (30, 1, STATUS_AUTOCOMMIT)
    );
    assert_eq!(
        joined(&got),
        "9:(0,'xxxxxxxx 9:(9,'xxxxxxxx 9:(18,'xxxxxxx 3:(27,'xxxxxxx"
    );
    // A row larger than a statement goes alone, for the server to refuse.
    let y = "y".repeat(1000);
    c.insert_rows_text(
        head,
        &[
            vec![1i64.into(), (&y).into()],
            vec![2i64.into(), "z".into()],
        ],
        "",
    )
    .unwrap();
    assert_eq!(joined(&got), "1:(1,'yyyyyyyy 1:(2,'z')");
    // Failures: a statement refused, rows of different lengths, rows of nothing, a value with
    // no literal; the connection stays usable.
    let e = c
        .insert_rows_text(head, &[vec![(-1i64).into(), "x".into()]], "")
        .unwrap_err();
    assert_eq!(e.server().map(|s| s.code), Some(1062), "{e}");
    assert!(
        c.insert_rows_text(
            "INSERT",
            &[vec![1i64.into(), 2i64.into()], vec![1i64.into()]],
            ""
        )
        .is_err(),
        "rows of different lengths"
    );
    assert!(
        c.insert_rows_text("INSERT", &[Vec::<Param<'_>>::new()], "")
            .is_err(),
        "rows of nothing"
    );
    assert_err(
        c.insert_rows_text(
            head,
            &[
                vec![1i64.into(), "a".into()],
                vec![2i64.into(), Param::Double(f64::NAN)],
            ],
            "",
        ),
        "row 2, value 2",
    );
    // NO_BACKSLASH_ESCAPES, as the server's status says.
    c.exec("SET sql_mode = 'NO_BACKSLASH_ESCAPES'", &[])
        .unwrap();
    joined(&got);
    c.insert_rows_text(head, &[vec![1i64.into(), r"\'".into()]], "")
        .unwrap();
    assert_eq!(joined(&got), r"1:(1,'\''')");
    // A closed connection.
    c.close().unwrap();
    assert!(
        c.insert_rows_text(head, &[vec![1i64.into(), "a".into()]], "")
            .is_err(),
        "closed"
    );
}

/// On a connection whose character set may hide a quote in a character, the rows go as
/// parameters.
#[test]
fn insert_rows_text_falls_back() {
    let got = Arc::new(Mutex::new(Vec::new()));
    let srv = serve(insert_fake(1 << 20, got.clone()));
    let mut c = dial_t(Config {
        collation: 28, // gbk_chinese_ci
        ..cfg(&srv.addr)
    });
    c.insert_rows_text(
        "INSERT INTO t (a, b) VALUES",
        &[vec![1i64.into(), "a".into()]],
        "",
    )
    .unwrap();
    assert_eq!(joined(&got), "execute");
}

/// `max_allowed_packet` not read fails the call.
#[test]
fn insert_rows_text_allowed_packet() {
    let srv = serve(|f| {
        f.login(FAKE_CAPS | CAP_DEPRECATE_EOF);
        f.cmd();
        f.fail(1227, "42000", "denied");
    });
    let mut c = dial_t(cfg(&srv.addr));
    assert!(
        c.insert_rows_text(
            "INSERT INTO t (a, b) VALUES",
            &[vec![1i64.into(), "a".into()]],
            ""
        )
        .is_err()
    );
}
