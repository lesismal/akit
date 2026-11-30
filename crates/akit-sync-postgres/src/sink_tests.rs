//! fit's `sync/postgres/sink` tests (`sink_test.go`, `edges_test.go`, `checkpoint_test.go`)
//! against the fake server in the process (`sink_fake.rs`, fit's `fake_test.go`).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::type_complexity
)]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use akit_config::sync::{PostgresSink as Conf, SinkModule};
use akit_sync::testconn::generate_record;
use akit_sync::{
    Ctx, Date, Field, Op, Options, Point, Record, Registry, Runtime, Sink, Time, Tx, Value,
    WriteError,
};

use crate::sink::PgSink;
use crate::sink_fake::{Fake, dump, key_of};
use crate::sink_values::{param, quote_table};
use crate::wire::{Error, ServerError};

/// A directory of the test's own, removed when it goes.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "akit-sync-pg-sink-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }

    fn file(&self, name: &str, body: &[u8]) -> String {
        let p = self.0.join(name);
        std::fs::write(&p, body).unwrap();
        p.to_string_lossy().into_owned()
    }

    fn s(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The sink's params of a pipeline's config, `params` a JSON object.
fn conf(params: &str) -> Result<Conf, String> {
    let src = format!(
        r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}}, "sinks": [{{"name": "s", "sink": {{"module": "postgres", "params": {params}}}}}]}}]}}}}"#
    );
    let c = akit_config::from_json(&src, None).map_err(|e| e.to_string())?;
    match &c.sync.unwrap().pipelines[0].sinks[0].sink {
        SinkModule::Postgres(p) => Ok((**p).clone()),
        other => panic!("{other:?}"),
    }
}

/// The sink as a pipeline loads it (the password's variable and the TLS files read).
fn load(params: &str) -> Result<PgSink, String> {
    PgSink::new(&conf(params)?, &Registry::standard())
}

/// The sink of `extra` params against `f`.
fn sink_of(f: &Fake, extra: &str) -> PgSink {
    let sep = if extra.is_empty() { "" } else { ", " };
    let c = conf(&format!(
        r#"{{"user": "akit", "sslmode": "disable"{sep}{extra}}}"#
    ))
    .unwrap();
    PgSink::with_dial(&c, f.dial()).unwrap()
}

fn col(name: &str, v: Value) -> Field {
    Field::new(name, v)
}

fn s(v: &str) -> Value {
    Value::String(v.to_owned())
}

/// A record of `ns` keyed by `id`.
fn rec(ns: &str, op: Option<Op>, id: i64, fields: Vec<Field>) -> Record {
    let mut r = Record::default();
    ns.clone_into(&mut r.namespace);
    r.op = op;
    r.key = Value::Map(vec![col("id", Value::Int(id))]);
    if op == Some(Op::Delete) {
        r.before = Value::Map(fields);
    } else {
        r.after = Value::Map(fields);
    }
    r
}

fn arcs(recs: Vec<Record>) -> Vec<Arc<Record>> {
    recs.into_iter().map(Arc::new).collect()
}

fn v(x: &str) -> Field {
    col("v", s(x))
}

const INS: Option<Op> = Some(Op::Insert);
const UPD: Option<Op> = Some(Op::Update);
const DEL: Option<Op> = Some(Op::Delete);
const MSG: Option<Op> = Some(Op::Message);

fn ddl(ns: &str) -> Record {
    let mut r = Record::default();
    ns.clone_into(&mut r.namespace);
    r.op = Some(Op::Ddl);
    r
}

fn rows(f: &Fake, table: &str, cols: &[&str]) -> String {
    dump(&f.table(table), cols)
}

/// A self-signed certificate and its key, as PEM files in `dir`.
fn cert_files(dir: &TempDir) -> (String, String) {
    use akio_crypto::pkey::PrivateKey;
    let key = PrivateKey::P256(akio_crypto::p256::SecretKey::generate().unwrap());
    let cert = akio_x509::CertificateParams::new(["c"])
        .self_signed(&key)
        .unwrap();
    (
        dir.file("c.pem", cert.to_pem().as_bytes()),
        dir.file("k.pem", key.to_pkcs8_pem().as_bytes()),
    )
}

#[test]
fn provision() {
    let dir = TempDir::new();
    let (cert, key) = cert_files(&dir);
    let not_pem = dir.file("x.pem", b"no");
    let missing = format!("{not_pem}.missing");
    let cases: Vec<(String, &str)> = vec![
        (r#"{"user": "u"}"#.into(), ""),
        (
            format!(
                r#"{{"user": "u", "password_env": "PATH", "ca_file": {cert:?}, "cert_file": {cert:?}, "key_file": {key:?}, "server_name": "db",
                "table": "public.{{namespace}}_copy", "key_columns": ["id"], "transactions": "source", "copy": "never"}}"#
            ),
            "",
        ),
        ("{}".into(), "user"),
        (
            r#"{"user": "u", "address": "a:b"}"#.into(),
            "not a host and port",
        ),
        (
            r#"{"user": "u", "password_env": "AKIT_TEST_PG_SINK_UNSET"}"#.into(),
            "not set",
        ),
        (
            r#"{"user": "u", "password_env": "1-x"}"#.into(),
            "not an environment variable's name",
        ),
        (
            format!(r#"{{"user": "u", "ca_file": {not_pem:?}}}"#),
            "holds no PEM certificate",
        ),
        (
            format!(r#"{{"user": "u", "ca_file": {missing:?}}}"#),
            "ca_file",
        ),
        (
            format!(r#"{{"user": "u", "cert_file": {not_pem:?}, "key_file": {not_pem:?}}}"#),
            "cert_file",
        ),
        (
            format!(r#"{{"user": "u", "cert_file": {cert:?}}}"#),
            "go together",
        ),
        (
            format!(r#"{{"user": "u", "sslmode": "disable", "ca_file": {cert:?}}}"#),
            "ca_file needs TLS",
        ),
        (
            r#"{"user": "u", "sslmode": "disable", "channel_binding": "require"}"#.into(),
            "channel binding needs TLS",
        ),
        (r#"{"user": "u", "table": "{table}"}"#.into(), "brace"),
        (
            r#"{"user": "u", "key_columns": ["a", "a"]}"#.into(),
            "named twice",
        ),
        (
            r#"{"user": "u", "key_columns": [""]}"#.into(),
            "without a name",
        ),
        (
            r#"{"user": "u", "max_statement_rows": 65536}"#.into(),
            "max_statement_rows",
        ),
        (r#"{"user": "u", "copy": "sometimes"}"#.into(), "copy"),
        (
            r#"{"user": "u", "checkpoint": "sink", "checkpoint_table": "a."}"#.into(),
            "checkpoint_table",
        ),
    ];
    for (params, want) in cases {
        let r = load(&params);
        match (want, r) {
            ("", Err(e)) => panic!("{params}: {e}"),
            ("", Ok(_)) => {}
            (w, Ok(_)) => panic!("{params}: no error, want {w:?}"),
            (w, Err(e)) => assert!(e.contains(w), "{params}: {e}, want {w:?}"),
        }
    }
    let c = conf(r#"{"user": "u", "timeout": "5s", "copy_min_rows": 3}"#).unwrap();
    assert_eq!(c.timeout(), Duration::from_secs(5));
    assert!(c.copies(3) && !c.copies(2));
    assert_eq!(conf(r#"{"user": "u"}"#).unwrap().max_statement_rows(), 1000);
}

#[test]
fn params() {
    let at = Time {
        secs: 1_767_323_045,
        nanos: 6000,
        offset: 3600,
    };
    for (v, want) in [
        (Value::Null, Value::Null),
        (Value::Bool(true), Value::Bool(true)),
        (Value::Int(-3), Value::Int(-3)),
        (Value::Uint(u64::MAX), Value::Uint(u64::MAX)),
        (Value::Float(0.5), Value::Float(0.5)),
        (Value::Decimal("1.50".into()), Value::Decimal("1.50".into())),
        (s("s"), s("s")),
        (Value::Bytes(vec![0, 1]), s("\\x0001")),
        (Value::Time(at), Value::Time(at)),
        (
            Value::Date(Date {
                year: 2026,
                month: 3,
                day: 4,
            }),
            Value::Date(Date {
                year: 2026,
                month: 3,
                day: 4,
            }),
        ),
        (
            Value::Json(r#"{"a":1}"#.into()),
            Value::Json(r#"{"a":1}"#.into()),
        ),
        (
            Value::Array(vec![
                Value::Int(1),
                Value::Null,
                Value::Map(vec![col("a", Value::Int(1))]),
            ]),
            Value::Array(vec![
                Value::Int(1),
                Value::Null,
                Value::Json(r#"{"a":1}"#.into()),
            ]),
        ),
        (
            Value::Map(vec![col("b", Value::Bytes(b"x".to_vec()))]),
            Value::Json(r#"{"b":"eA=="}"#.into()),
        ),
    ] {
        assert_eq!(param(&v).unwrap(), want, "{v:?}");
    }
    for v in [
        s("a\0"),
        Value::Array(vec![s("\0")]),
        Value::Map(vec![col("s", s("\0"))]),
    ] {
        assert!(param(&v).is_err(), "{v:?}");
    }
    assert_eq!(quote_table("shop.orders").unwrap(), r#""shop"."orders""#);
    assert_eq!(quote_table("a\"b").unwrap(), r#""a""b""#);
    assert!(quote_table("a\0b").is_err());
    // A map holding what JSON cannot say is refused, not written (edges_test.go).
    let e = param(&Value::Map(vec![col("f", Value::Float(f64::NAN))])).unwrap_err();
    assert!(e.contains("not a JSON number"), "{e}");
}

#[test]
fn write() {
    let f = Fake::new();
    let sk = sink_of(&f, r#""max_statement_rows": 2, "copy": "never""#);
    let cx = Ctx::new();
    let batch = arcs(vec![
        rec("shop.a", INS, 1, vec![v("a1")]),
        rec("shop.a", INS, 2, vec![v("a2")]),
        // The same key: replaces the row in the statement.
        rec("shop.a", UPD, 1, vec![v("a1'")]),
        // A statement of its own: two rows at most.
        rec("shop.a", INS, 3, vec![v("a3")]),
        ddl("shop.a"),
        rec("shop.b", INS, 1, vec![col("id", Value::Int(1)), v("b1")]),
        // Only the key's column: DO NOTHING.
        rec("shop.b", INS, 2, vec![]),
        rec("shop.a", DEL, 2, vec![v("a2")]),
        rec("shop.a", DEL, 2, vec![v("a2")]),
        rec("shop.a", MSG, 4, vec![v("a4")]),
    ]);
    sk.write(&cx, &batch).unwrap();
    assert_eq!(rows(&f, r#""shop"."a""#, &["id", "v"]), "[1|a1' 3|a3 4|a4]");
    assert_eq!(rows(&f, r#""shop"."b""#, &["id", "v"]), "[1|b1 2|NULL]");
    let up = r#"INSERT INTO "shop"."a" ("v","id") VALUES ($1,$2),($3,$4) ON CONFLICT ("id") DO UPDATE SET "v" = EXCLUDED."v""#;
    assert_eq!(
        f.statements(),
        [
            "BEGIN",
            up,
            up,
            r#"INSERT INTO "shop"."b" ("id","v") VALUES ($1,$2) ON CONFLICT ("id") DO UPDATE SET "v" = EXCLUDED."v""#,
            r#"INSERT INTO "shop"."b" ("id") VALUES ($1) ON CONFLICT ("id") DO NOTHING"#,
            r#"DELETE FROM "shop"."a" WHERE "id" IN ($1)"#,
            r#"INSERT INTO "shop"."a" ("v","id") VALUES ($1,$2) ON CONFLICT ("id") DO UPDATE SET "v" = EXCLUDED."v""#,
            "COMMIT",
        ]
    );
    // Written again, the same rows.
    sk.write(&cx, &batch).unwrap();
    assert_eq!(rows(&f, r#""shop"."a""#, &["id", "v"]), "[1|a1' 3|a3 4|a4]");
    // Nothing to write: no transaction.
    f.clear_log();
    sk.write(&cx, &arcs(vec![ddl("")])).unwrap();
    assert!(f.statements().is_empty());
    sk.test(&cx).unwrap();
    assert_eq!(f.conns(), 1, "connections, want 1 kept");
}

#[test]
fn keys() {
    let f = Fake::new();
    let cx = Ctx::new();
    let sk = sink_of(
        &f,
        r#""key_columns": ["a", "b"], "table": "t_{$namespace}""#,
    );
    let mut r = Record::default();
    "x".clone_into(&mut r.namespace);
    r.op = INS;
    r.key = Value::Map(vec![col("a", Value::Int(1))]);
    r.after = Value::Map(vec![col("b", s("k")), col("v", Value::Int(5))]);
    let mut d = Record::default();
    "x".clone_into(&mut d.namespace);
    d.op = DEL;
    d.key = Value::Map(vec![col("a", Value::Int(1))]);
    d.before = Value::Map(vec![col("b", s("k"))]);
    sk.write(&cx, &arcs(vec![r])).unwrap();
    assert_eq!(rows(&f, r#""t_x""#, &["a", "b", "v"]), "[1|k|5]");
    sk.write(&cx, &arcs(vec![d])).unwrap();
    let st = f.statements();
    assert_eq!(
        st[st.len() - 2],
        r#"DELETE FROM "t_x" WHERE ("a","b") IN (($1,$2))"#
    );
    assert!(f.table(r#""t_x""#).is_empty());
    // A scalar key, for one key column.
    let s1 = sink_of(&f, r#""key_columns": ["id"]"#);
    let mut sc = Record::default();
    "y".clone_into(&mut sc.namespace);
    sc.op = INS;
    sc.key = Value::Int(9);
    sc.after = Value::Map(vec![col("v", Value::Int(1))]);
    s1.write(&cx, &arcs(vec![sc])).unwrap();
    assert_eq!(rows(&f, r#""y""#, &["id", "v"]), "[9|1]");
}

fn bad_at(e: &WriteError, i: usize) -> bool {
    e.index == Some(i) && e.permanent
}

#[test]
fn record_errors() {
    let f = Fake::new();
    let cx = Ctx::new();
    let sk = sink_of(&f, "");
    let skk = sink_of(&f, r#""key_columns": ["k"]"#);
    let good = rec(
        "t",
        INS,
        1,
        vec![col("v", Value::Int(1)), col("k", Value::Int(1))],
    );
    let keyed = |key: Value, after: Value, op| {
        let mut r = Record::default();
        "t".clone_into(&mut r.namespace);
        r.op = op;
        r.key = key;
        r.after = after;
        r
    };
    let id_map = |v: Value| Value::Map(vec![col("id", v)]);
    let cases: Vec<(&PgSink, Record, &str)> = vec![
        (
            &sk,
            keyed(id_map(Value::Int(1)), Value::Null, None),
            "operation",
        ),
        (&sk, rec("", INS, 1, vec![]), "not a table's name"),
        (&sk, rec("a.", INS, 1, vec![]), "not a table's name"),
        (&sk, rec("a\0", INS, 1, vec![]), "NUL"),
        (
            &sk,
            keyed(id_map(Value::Int(1)), Value::Null, INS),
            "not a map of columns",
        ),
        (
            &sk,
            keyed(Value::Int(1), Value::Map(vec![]), INS),
            "set key_columns",
        ),
        (&sk, rec("t", INS, 1, vec![col("v", s("\0"))]), "column v"),
        (&sk, rec("t", INS, 1, vec![col("v\0", s("x"))]), "NUL"),
        (
            &sk,
            rec(
                "t",
                INS,
                1,
                vec![col("v", Value::Int(1)), col("v", Value::Int(2))],
            ),
            "twice",
        ),
        (
            &sk,
            {
                let mut r = keyed(id_map(s("\0")), Value::Null, DEL);
                r.before = Value::Null;
                r
            },
            "key column id",
        ),
        (
            &skk,
            rec("t", INS, 1, vec![col("v", Value::Int(1))]),
            "no key column k",
        ),
        (
            &skk,
            keyed(Value::Map(vec![col("k", s("\0"))]), Value::Map(vec![]), INS),
            "key column k",
        ),
    ];
    for (sk, r, want) in cases {
        let what = format!("{r:?}");
        let e = sk.write(&cx, &arcs(vec![good.clone(), r])).unwrap_err();
        assert!(
            bad_at(&e, 1) && e.error.contains(want),
            "{what}: {e:?}, want {want:?}"
        );
    }
    assert_eq!(f.table(r#""t""#).len(), 1, "the record before the bad one");
}

/// Fails each statement with an argument `bad` with the SQLSTATE `code`.
fn bad(code: &'static str) -> impl FnMut(&str, &[Option<String>]) -> String + Send + 'static {
    move |_: &str, args: &[Option<String>]| {
        if args.iter().any(|a| a.as_deref() == Some("bad")) {
            code.to_owned()
        } else {
            String::new()
        }
    }
}

fn whole(e: &WriteError) -> bool {
    e.index.is_none() && !e.permanent
}

#[test]
fn server_errors() {
    let f = Fake::new();
    let cx = Ctx::new();
    let sk = sink_of(&f, r#""copy": "never""#);
    let batch = arcs(vec![
        rec("t", INS, 1, vec![v("a")]),
        rec("t", INS, 2, vec![v("b")]),
        rec("t", INS, 3, vec![v("bad")]),
        rec("t", INS, 4, vec![v("d")]),
    ]);
    // Refused for good: the rows before it written, one at a time.
    f.set_inject(bad("22P02"));
    let e = sk.write(&cx, &batch).unwrap_err();
    assert!(bad_at(&e, 2), "{e:?}");
    assert_eq!(rows(&f, r#""t""#, &["id", "v"]), "[1|a 2|b]");
    // Refused only together: written one at a time.
    f.set_inject(|sql: &str, _: &[Option<String>]| {
        if sql.matches('$').count() > 2 {
            "21000".into()
        } else {
            String::new()
        }
    });
    sk.write(&cx, &batch[3..]).unwrap();
    let cases: Vec<Box<dyn FnMut(&str, &[Option<String>]) -> String + Send>> = vec![
        // The table missing: tried again.
        Box::new(bad("42P01")),
        // A connection lost.
        Box::new(|sql: &str, _: &[Option<String>]| {
            if sql.starts_with("INSERT") {
                "drop".into()
            } else {
                String::new()
            }
        }),
        // BEGIN refused.
        Box::new(|sql: &str, _: &[Option<String>]| {
            if sql == "BEGIN" {
                "57P01".into()
            } else {
                String::new()
            }
        }),
        // COMMIT refused.
        Box::new(|sql: &str, _: &[Option<String>]| {
            if sql == "COMMIT" {
                "40001".into()
            } else {
                String::new()
            }
        }),
    ];
    for c in cases {
        f.set_inject(c);
        let e = sk.write(&cx, &batch[2..3]).unwrap_err();
        assert!(whole(&e), "{e:?}");
    }
    // Errors while looking for the bad record: nothing written.
    for after in [
        "BEGIN",
        "SAVEPOINT akit_sync",
        "ROLLBACK TO SAVEPOINT akit_sync",
        "COMMIT",
        "INSERT",
    ] {
        // The rows are refused together, and the bad one alone; once looking one at a time
        // (after the first ROLLBACK), the first statement named after fails as a connection's
        // would.
        let (mut looking, mut done) = (false, false);
        let mut b = bad("23505");
        f.set_inject(move |sql: &str, args: &[Option<String>]| {
            if sql == "ROLLBACK" {
                looking = true;
            } else if looking && !done && sql.starts_with(after) {
                done = true;
                return if after == "INSERT" { "08006" } else { "57P01" }.into();
            }
            b(sql, args)
        });
        let before = rows(&f, r#""t""#, &["id", "v"]);
        let e = sk
            .write(
                &cx,
                &arcs(vec![
                    rec("t", INS, 7, vec![v("x")]),
                    rec("t", INS, 8, vec![v("bad")]),
                ]),
            )
            .unwrap_err();
        assert!(whole(&e), "{after}: {e:?}");
        if after != "COMMIT" {
            assert_eq!(rows(&f, r#""t""#, &["id", "v"]), before, "{after}: written");
        }
    }
    // No server.
    f.clear_inject();
    let c = conf(r#"{"user": "akit", "sslmode": "disable"}"#).unwrap();
    let s2 = PgSink::with_dial(&c, crate::sink_fake::dial_to("127.0.0.1:1")).unwrap();
    assert!(s2.write(&cx, &batch[..1]).is_err());
    assert!(s2.test(&cx).is_err());
}

#[test]
fn pool() {
    let f = Fake::new();
    let cx = Ctx::new();
    let sk = sink_of(&f, r#""timeout": "5s""#);
    assert!(sk.parallel_writes());
    assert_eq!(sk.timeout(), Duration::from_secs(5));
    let c = sk.get(&cx).unwrap();
    sk.close();
    // Closed, not kept.
    sk.put(c, &cx);
    assert_eq!(sk.idle(), 0, "a connection kept after close");
    // A connection of another context is not used again.
    let sk = sink_of(&f, "");
    sk.test(&cx).unwrap();
    assert_eq!(sk.idle(), 1);
    let before = f.conns();
    sk.test(&Ctx::new()).unwrap();
    assert_eq!(f.conns(), before + 1);
    assert_eq!(sk.idle(), 1);
}

#[test]
fn permanents() {
    for (code, want) in [
        ("22P02", true),
        ("23505", true),
        ("23502", true),
        ("42P01", false),
        ("40001", false),
        ("21000", false),
    ] {
        let e = Error::Server(Box::new(ServerError {
            code: code.into(),
            ..ServerError::default()
        }));
        assert_eq!(crate::sink::permanent(&e), want, "{code}");
    }
    assert!(!crate::sink::permanent(&Error::Other("x".into())));
}

#[test]
fn copy() {
    let f = Fake::new();
    let cx = Ctx::new();
    let sk = sink_of(&f, r#""copy_min_rows": 3"#);
    let mut batch = Vec::new();
    for i in 0..5 {
        batch.push(rec(
            "t",
            INS,
            i,
            vec![
                col("v", s(&format!("v\t{i}\\"))),
                col("n", Value::Null),
                col("b", Value::Bytes(vec![1, 2])),
            ],
        ));
    }
    batch.push(rec(
        "t",
        INS,
        0,
        vec![
            col("v", s("again")),
            col("n", Value::Null),
            col("b", Value::Bytes(Vec::new())),
        ],
    ));
    let batch = arcs(batch);
    sk.write(&cx, &batch).unwrap();
    assert_eq!(
        rows(&f, r#""t""#, &["id", "v", "n", "b"]),
        "[0|again|NULL|\\x 1|v\t1\\|NULL|\\x0102 2|v\t2\\|NULL|\\x0102 3|v\t3\\|NULL|\\x0102 4|v\t4\\|NULL|\\x0102]"
    );
    let st = f.statements();
    assert_eq!(st.len(), 5, "{st:?}");
    assert_eq!(
        st[1],
        r#"CREATE TEMPORARY TABLE "akit_sync_copy_1" ON COMMIT DROP AS SELECT "v","n","b","id" FROM "t" WITH NO DATA"#
    );
    assert_eq!(
        st[2],
        r#"COPY "akit_sync_copy_1" ("v","n","b","id") FROM STDIN"#
    );
    assert_eq!(
        st[3],
        r#"INSERT INTO "t" ("v","n","b","id") SELECT "v","n","b","id" FROM "akit_sync_copy_1" ON CONFLICT ("id") DO UPDATE SET "v" = EXCLUDED."v", "n" = EXCLUDED."n", "b" = EXCLUDED."b""#
    );
    // Two rows: not copied; with copy always, copied.
    f.clear_log();
    sk.write(&cx, &batch[..2]).unwrap();
    assert!(!f.statements().join(";").contains("COPY"));
    let sa = sink_of(&f, r#""copy": "always""#);
    f.clear_log();
    sa.write(&cx, &batch[..1]).unwrap();
    assert!(f.statements().join(";").contains("COPY"));
    // Each step refused.
    for step in ["CREATE", "COPY", "INSERT"] {
        f.set_inject(move |sql: &str, _: &[Option<String>]| {
            if sql.starts_with(step) {
                "42501".into()
            } else {
                String::new()
            }
        });
        let e = sa.write(&cx, &batch[..1]).unwrap_err();
        assert!(whole(&e), "{step}: {e:?}");
    }
    // A row COPY cannot write: aborted.
    f.clear_inject();
    let weird = Arc::new(rec("t", INS, 1, vec![col("v", Value::Int(1))]));
    sa.write(&cx, std::slice::from_ref(&weird)).unwrap();
    let mut it = sa.build(&weird);
    it.vals[0] = Value::Map(Vec::new());
    sa.with_w(&cx, |w| {
        w.exec_test("BEGIN").unwrap();
        assert!(sa.copy_in(w, &[&it]).is_err());
        w.exec_test("ROLLBACK").unwrap();
    });
    // The connection goes on.
    sa.write(&cx, std::slice::from_ref(&weird)).unwrap();
}

/// A record of the source transaction `tx`, the first or the last of it as said.
fn tx_rec(id: i64, val: &str, tx: &str, first: bool, last: bool) -> Record {
    let mut r = rec("t", INS, id, vec![v(val)]);
    r.tx = Tx {
        id: tx.to_owned(),
        first,
        last,
    };
    r
}

fn fail_on(
    stmt: &'static str,
    code: &'static str,
) -> impl FnMut(&str, &[Option<String>]) -> String + Send + 'static {
    move |sql: &str, _: &[Option<String>]| {
        if sql == stmt {
            code.to_owned()
        } else {
            String::new()
        }
    }
}

#[test]
fn source_transactions() {
    let f = Fake::new();
    let cx = Ctx::new();
    let sk = sink_of(&f, r#""transactions": "source", "copy": "never""#);
    let rows = || rows(&f, r#""t""#, &["id", "v"]);

    // A transaction across three batches is written with its last record.
    sk.write(
        &cx,
        &arcs(vec![
            tx_rec(1, "a", "", false, false),
            tx_rec(2, "b", "x", true, false),
        ]),
    )
    .unwrap();
    assert_eq!(rows(), "[1|a]");
    sk.write(&cx, &arcs(vec![tx_rec(3, "c", "x", false, false)]))
        .unwrap();
    assert_eq!(rows(), "[1|a]");
    // Tried again after an error, the held records with it.
    f.set_inject(fail_on("COMMIT", "40001"));
    let last = arcs(vec![
        tx_rec(4, "d", "x", false, true),
        tx_rec(5, "e", "y", true, false),
    ]);
    assert!(sk.write(&cx, &last).is_err());
    f.clear_inject();
    sk.write(&cx, &last).unwrap();
    assert_eq!(rows(), "[1|a 2|b 3|c 4|d]");
    // The held transaction y is dropped when the pipeline goes back to its checkpoint and sends
    // it again from its first record.
    sk.write(
        &cx,
        &arcs(vec![
            tx_rec(5, "e", "y", true, false),
            tx_rec(6, "f", "y", false, true),
        ]),
    )
    .unwrap();
    assert_eq!(rows(), "[1|a 2|b 3|c 4|d 5|e 6|f]");

    // A record refused for good: its transaction is not written, and its records after it are
    // dropped.
    f.set_inject(bad("23514"));
    let z = arcs(vec![
        tx_rec(7, "g", "z", true, false),
        tx_rec(8, "bad", "z", false, false),
        tx_rec(9, "i", "z", false, false),
        tx_rec(10, "j", "z", false, true),
        tx_rec(11, "k", "", false, false),
    ]);
    let e = sk.write(&cx, &z).unwrap_err();
    assert!(
        bad_at(&e, 1) && e.error.contains("transaction z") && sk.held().drop == "z",
        "{e:?}"
    );
    sk.write(&cx, &z[2..3]).unwrap();
    sk.write(&cx, &z[3..]).unwrap();
    assert_eq!(rows(), "[11|k 1|a 2|b 3|c 4|d 5|e 6|f]");
    // A held record refused: the transaction fails at the batch's first.
    sk.write(&cx, &arcs(vec![tx_rec(12, "bad", "w", true, false)]))
        .unwrap();
    let e = sk
        .write(&cx, &arcs(vec![tx_rec(13, "m", "w", false, true)]))
        .unwrap_err();
    assert!(bad_at(&e, 0) && sk.held().drop.is_empty(), "{e:?}");
    // A record that cannot be built: its transaction before it not written, those before that
    // are.
    f.clear_inject();
    sk.write(
        &cx,
        &arcs(vec![
            tx_rec(14, "n", "", false, false),
            tx_rec(15, "o", "v", true, false),
            tx_rec(16, "p", "v", false, false),
            tx_rec(17, "q", "v", false, true),
        ]),
    )
    .unwrap();
    let mut broken = tx_rec(22, "p", "v2", false, false);
    broken.op = None;
    let e = sk
        .write(
            &cx,
            &arcs(vec![
                tx_rec(20, "n", "", false, false),
                tx_rec(21, "o", "v2", true, false),
                broken,
                tx_rec(23, "q", "v2", false, true),
            ]),
        )
        .unwrap_err();
    assert!(bad_at(&e, 2) && sk.held().drop == "v2", "{e:?}");
    sk.write(&cx, &[]).unwrap();
    assert_eq!(
        rows(),
        "[11|k 14|n 15|o 16|p 17|q 1|a 20|n 2|b 3|c 4|d 5|e 6|f]"
    );
    // A record without a transaction that cannot be built.
    let mut nop = rec("t", INS, 18, vec![]);
    nop.op = None;
    let e = sk.write(&cx, &arcs(vec![nop])).unwrap_err();
    assert!(e.index == Some(0) && sk.held().drop.is_empty(), "{e:?}");
    // Refused when the transaction ends the batch: nothing dropped after.
    f.set_inject(bad("23514"));
    let e = sk
        .write(&cx, &arcs(vec![tx_rec(19, "bad", "u", true, true)]))
        .unwrap_err();
    assert!(e.index == Some(0) && sk.held().drop.is_empty(), "{e:?}");
    // Other errors leave the held records held.
    f.set_inject(fail_on("BEGIN", "57P01"));
    sk.write(&cx, &arcs(vec![tx_rec(20, "r", "s", true, false)]))
        .unwrap();
    let e = sk
        .write(&cx, &arcs(vec![tx_rec(21, "s", "s", false, true)]))
        .unwrap_err();
    assert!(whole(&e) && sk.held().items.len() == 1, "{e:?}");
    // A batch of another transaction after an error drops the held one only once it is
    // written.
    let e = sk
        .write(&cx, &arcs(vec![tx_rec(30, "t", "o", true, true)]))
        .unwrap_err();
    assert!(whole(&e) && sk.held().items.len() == 1, "{e:?}");
    f.clear_inject();
    sk.write(&cx, &arcs(vec![tx_rec(30, "t", "o", true, true)]))
        .unwrap();
    assert!(sk.held().items.is_empty());
}

/// fit's `TestPipelineAcrossKills`: generate's records, in transactions, written through a
/// pipeline killed at every crash point and started again from its checkpoint: the table ends
/// as one written without a crash.
#[test]
fn pipeline_across_kills() {
    const TOTAL: u64 = 300;
    let cols = [
        "id", "name", "count", "score", "price", "even", "blob", "at", "day", "doc", "tags", "none",
    ];
    for mode in ["batch", "source"] {
        let f = Fake::new();
        let want = Fake::new();
        let reference = sink_of(&want, "");
        let all: Vec<Arc<Record>> = (0..TOTAL)
            .map(|n| Arc::new(generate_record("public.records", n, TOTAL, 4)))
            .collect();
        reference.write(&Ctx::new(), &all).unwrap();
        let expect = rows(&want, r#""public"."records""#, &cols);
        assert_ne!(expect, "[]");
        let dir = TempDir::new();
        let cfg = akit_config::from_json(
            &format!(
                r#"{{"sync": {{"state_dir": {state:?}, "pipelines": [{{"name": "p", "checkpoint_interval": "1ms", "queue": {{"max_records": 40}},
                "source": {{"module": "generate", "params": {{"records": {TOTAL}, "tx_size": 4, "namespace": "public.records"}}}},
                "sinks": [{{"name": "pg", "batch": {{"max_records": 7, "max_wait": "1ms"}},
                    "sink": {{"module": "postgres", "params": {{"address": {addr:?}, "user": "akit", "sslmode": "disable", "transactions": {mode:?}, "copy_min_rows": 3}}}}}}]}}]}}}}"#,
                state = dir.s(),
                addr = f.addr(),
            ),
            None,
        )
        .unwrap()
        .sync
        .unwrap();
        let options = |crash| Options {
            registry: crate::register(Registry::standard()),
            crash,
            log: Some(Arc::new(|_, _| {})),
            ..Options::default()
        };
        for round in 0..12usize {
            let at = Point::ALL[round % Point::ALL.len()];
            let nth = u32::try_from(1 + round * 5).unwrap();
            let seen = Arc::new(AtomicU32::new(0));
            let rt = Runtime::new(options(Some(Arc::new(move |_: &str, p: Point| {
                p == at && seen.fetch_add(1, Ordering::SeqCst) + 1 == nth
            }))));
            rt.apply(Some(&cfg)).unwrap();
            std::thread::sleep(Duration::from_millis(20));
            rt.close(Duration::from_secs(10));
        }
        let rt = Runtime::new(options(None));
        rt.apply(Some(&cfg)).unwrap();
        // A hang guard.
        let deadline = Instant::now() + Duration::from_secs(60);
        while rows(&f, r#""public"."records""#, &cols) != expect && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        rt.close(Duration::from_secs(10));
        assert_eq!(
            rows(&f, r#""public"."records""#, &cols),
            expect,
            "{mode}: the table differs"
        );
    }
}

/// edges_test.go's `TestGroupsAcrossSkips`: a DDL between rows of one table does not split their
/// statement, and deletes of several keys go in one statement.
#[test]
fn groups_across_skips() {
    let f = Fake::new();
    let cx = Ctx::new();
    let sk = sink_of(&f, r#""copy": "never""#);
    sk.write(
        &cx,
        &arcs(vec![
            rec("t", INS, 1, vec![v("a")]),
            ddl("t"),
            rec("t", INS, 2, vec![v("b")]),
            rec("t", INS, 3, vec![v("c")]),
            rec("t", DEL, 1, vec![v("a")]),
            rec("t", DEL, 3, vec![v("c")]),
        ]),
    )
    .unwrap();
    assert_eq!(rows(&f, r#""t""#, &["id", "v"]), "[2|b]");
    assert_eq!(
        f.statements(),
        [
            "BEGIN",
            r#"INSERT INTO "t" ("v","id") VALUES ($1,$2),($3,$4),($5,$6) ON CONFLICT ("id") DO UPDATE SET "v" = EXCLUDED."v""#,
            r#"DELETE FROM "t" WHERE "id" IN ($1,$2)"#,
            "COMMIT",
        ]
    );
}

/// A run longer than 65,535 parameters allow is split: the statement's rows bounded by the
/// parameters as well as by `max_statement_rows`.
#[test]
fn statements_bounded_by_parameters() {
    let f = Fake::new();
    let cx = Ctx::new();
    let sk = sink_of(&f, r#""copy": "never", "max_statement_rows": 65535"#);
    let wide: Vec<Field> = (0..999)
        .map(|i| col(&format!("c{i}"), Value::Int(i)))
        .collect();
    let batch = arcs((0..70).map(|i| rec("t", INS, i, wide.clone())).collect());
    sk.write(&cx, &batch).unwrap();
    // 1,000 parameters a row: 65 rows a statement.
    let st = f.statements();
    assert_eq!(st.len(), 4, "{}", st.len());
    assert_eq!(st[1].matches("),(").count(), 64);
    assert_eq!(f.table(r#""t""#).len(), 70);
}

const CK: &str = r#""_akit_sync_checkpoints""#;

/// Gives each record a position, its index after `base`.
fn positioned(base: usize, recs: Vec<Record>) -> Vec<Arc<Record>> {
    recs.into_iter()
        .enumerate()
        .map(|(i, mut r)| {
            r.position = Some(format!(r#"{{"n":{}}}"#, base + i));
            Arc::new(r)
        })
        .collect()
}

/// The checkpoint table's row of pipeline `p`: its lineage and position.
fn kept_row(f: &Fake, table: &str) -> String {
    let t = f.table(table);
    let Some(r) = t.get(&key_of(&[Some("p".into())])) else {
        return String::new();
    };
    format!(
        "{} {}",
        r["\"lineage\""].clone().unwrap_or_default(),
        r["\"position\""].clone().unwrap_or_default()
    )
}

/// With `checkpoint: sink`, each commit writes the position of its last record that ends a
/// source transaction, a held transaction's not until its last; `read_checkpoint` reads it back
/// and drops what was held.
#[test]
fn checkpoint_in_transaction() {
    let f = Fake::new();
    let cx = Ctx::new();
    let sk = sink_of(&f, r#""checkpoint": "sink", "copy": "never""#);
    assert!(sk.keeps_checkpoint());
    assert_eq!(sk.read_checkpoint(&cx, "p", "L1").unwrap(), None);
    let rows = || rows(&f, r#""t""#, &["id", "v"]);
    let batch = positioned(
        0,
        vec![
            tx_rec(1, "a", "x", true, false),
            tx_rec(2, "b", "x", false, true),
            tx_rec(3, "c", "y", true, false),
        ],
    );
    sk.write(&cx, &batch).unwrap();
    assert_eq!(rows(), "[1|a 2|b]");
    assert_eq!(kept_row(&f, CK), r#"L1 {"n":1}"#);
    // A new run drops y's first record, held.
    assert_eq!(
        sk.read_checkpoint(&cx, "p", "L2").unwrap(),
        Some((r#"{"n":1}"#.to_owned(), "L1".to_owned()))
    );
    sk.write(&cx, &positioned(3, vec![tx_rec(4, "d", "y", false, true)]))
        .unwrap();
    assert_eq!(rows(), "[1|a 2|b 4|d]");
    assert_eq!(kept_row(&f, CK), r#"L2 {"n":3}"#);
    // A DDL alone commits nothing; its position goes with the next.
    sk.write(&cx, &positioned(4, vec![ddl("t")])).unwrap();
    assert_eq!(kept_row(&f, CK), r#"L2 {"n":3}"#);
}

/// A source transaction refused leaves the checkpoint at the one before it, written with it.
#[test]
fn checkpoint_refused() {
    let f = Fake::new();
    let cx = Ctx::new();
    let sk = sink_of(
        &f,
        r#""checkpoint": "sink", "checkpoint_table": "ops.ck", "copy": "never""#,
    );
    sk.read_checkpoint(&cx, "p", "L").unwrap();
    f.set_inject(bad("22001"));
    let batch = positioned(
        0,
        vec![
            tx_rec(1, "a", "x", true, true),
            tx_rec(2, "b", "y", true, false),
            tx_rec(3, "bad", "y", false, true),
            tx_rec(4, "d", "", false, false),
        ],
    );
    let e = sk.write(&cx, &batch).unwrap_err();
    assert!(e.index == Some(2), "{e:?}");
    assert_eq!(kept_row(&f, r#""ops"."ck""#), r#"L {"n":0}"#);
    // Written one at a time after all, every record committed.
    sk.held().drop.clear();
    let mut once = false;
    f.set_inject(move |sql: &str, args: &[Option<String>]| {
        if sql.starts_with(r#"INSERT INTO "t""#) && args.len() > 2 && !once {
            once = true;
            return "21000".into();
        }
        String::new()
    });
    sk.write(
        &cx,
        &positioned(
            5,
            vec![
                tx_rec(5, "e", "z", true, false),
                tx_rec(6, "f", "z", false, true),
            ],
        ),
    )
    .unwrap();
    assert_eq!(kept_row(&f, r#""ops"."ck""#), r#"L {"n":6}"#);
}

/// A failure reading the checkpoint, or writing it at a commit, is the call's error, nothing
/// committed, and the next call goes on.
#[test]
fn checkpoint_failures() {
    let ck_insert = format!("INSERT INTO {CK}");
    for stage in ["CREATE", "SELECT", ck_insert.as_str(), "one by one"] {
        let f = Fake::new();
        let cx = Ctx::new();
        let sk = sink_of(&f, r#""checkpoint": "sink", "copy": "never""#);
        let mut n = 0;
        let (st, ck) = (stage.to_owned(), ck_insert.clone());
        f.set_inject(move |sql: &str, args: &[Option<String>]| {
            if st == "one by one" {
                if sql.starts_with(r#"INSERT INTO "t""#) && args.len() > 2 {
                    return "21000".into();
                }
                if sql.starts_with(&ck) {
                    n += 1;
                    if n == 1 {
                        return "57P01".into();
                    }
                }
            } else if sql.starts_with(&st) {
                return "57P01".into();
            }
            String::new()
        });
        let recs = positioned(
            0,
            vec![
                tx_rec(1, "a", "", false, false),
                tx_rec(2, "b", "", false, false),
            ],
        );
        let r = sk
            .read_checkpoint(&cx, "p", "L")
            .map(|_| ())
            .and_then(|()| sk.write(&cx, &recs).map_err(|e| e.to_string()));
        assert!(r.is_err(), "{stage}");
        assert_eq!(rows(&f, r#""t""#, &["id", "v"]), "[]", "{stage}");
        if stage != "one by one" {
            f.clear_inject();
        }
        sk.read_checkpoint(&cx, "p", "L").unwrap();
        sk.write(&cx, &recs).unwrap();
        assert_eq!(kept_row(&f, CK), r#"L {"n":1}"#, "{stage}");
    }
    // A refusal one at a time whose checkpoint fails.
    let f = Fake::new();
    let cx = Ctx::new();
    let sk = sink_of(&f, r#""checkpoint": "sink", "copy": "never""#);
    sk.read_checkpoint(&cx, "p", "L").unwrap();
    let mut b = bad("22001");
    let ck = ck_insert.clone();
    f.set_inject(move |sql: &str, args: &[Option<String>]| {
        if sql.starts_with(&ck) {
            return "57P01".into();
        }
        b(sql, args)
    });
    let e = sk
        .write(
            &cx,
            &positioned(
                0,
                vec![
                    tx_rec(1, "a", "", false, false),
                    tx_rec(2, "bad", "", false, false),
                ],
            ),
        )
        .unwrap_err();
    assert!(whole(&e), "{e:?}");
    // No server.
    let sk = load(r#"{"address": "127.0.0.1:1", "user": "akit", "sslmode": "disable", "checkpoint": "sink", "timeout": "5s"}"#).unwrap();
    assert!(sk.read_checkpoint(&cx, "p", "L").is_err());
}

/// `checkpoint: file` reads and writes nothing; batch cannot go with checkpoint sink.
#[test]
fn checkpoint_off() {
    let f = Fake::new();
    let cx = Ctx::new();
    let sk = sink_of(&f, r#""copy": "never""#);
    assert!(!sk.keeps_checkpoint());
    assert_eq!(sk.read_checkpoint(&cx, "p", "L").unwrap(), None);
    assert!(f.statements().is_empty());
    sk.write(&cx, &positioned(0, vec![tx_rec(1, "a", "", false, false)]))
        .unwrap();
    assert!(f.table(CK).is_empty());
    let e = load(r#"{"user": "u", "checkpoint": "sink", "transactions": "batch"}"#).unwrap_err();
    assert!(e.contains("transactions"), "{e}");
}

/// A batch that takes longer than `timeout` stops sending statements, and fails whole.
#[test]
fn batch_timeout() {
    let f = Fake::new();
    let cx = Ctx::new();
    let sk = sink_of(&f, r#""copy": "never", "timeout": "1s""#);
    f.set_inject(|sql: &str, _: &[Option<String>]| {
        if sql.starts_with("INSERT") {
            std::thread::sleep(Duration::from_millis(600));
        }
        String::new()
    });
    let e = sk
        .write(
            &cx,
            &arcs(vec![
                rec("t", INS, 1, vec![v("a")]),
                rec("u", INS, 2, vec![v("b")]),
                rec("w", INS, 3, vec![v("c")]),
            ]),
        )
        .unwrap_err();
    assert!(whole(&e) && e.error.contains("timeout"), "{e:?}");
    assert!(f.table(r#""t""#).is_empty());
}
