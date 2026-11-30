//! fit's `mongo_test.go`: the client against the sets: every BSON type written from record
//! values and read back, cursors, a command cut by its deadline, a wrong password, TLS, and a
//! failover.

use std::time::{Duration, Instant};

use akit_sync::{Date, Field, Time, Value};
use akit_sync_mongo::doc;
use akit_sync_mongo::wire::{
    A, Bson, CursorOptions, Error, ObjectId, Raw, Sequence, Tls, is_net_error, is_not_primary,
    marshal, marshal_value,
};

use crate::{client, drop_db, guard, int_of, run, run_seqs, sets};

fn map(fs: Vec<(&str, Value)>) -> Value {
    Value::Map(fs.into_iter().map(|(k, v)| Field::new(k, v)).collect())
}

fn s(v: &str) -> Value {
    Value::String(v.to_owned())
}

fn plain(v: &Value) -> String {
    let mut b = String::new();
    akit_sync::append_plain(&mut b, v).unwrap();
    b
}

/// fit's `TestMongoWire`.
#[test]
fn mongo_wire() {
    let (_serial, sets) = sets("mongo_wire");
    for set in sets {
        eprintln!("{}", set.name);
        let ctx = guard(Duration::from_secs(5 * 60));
        let c = client(&set.uri, |_| {});
        let db = crate::db_name("wire", &set);
        let coll = "docs";
        let _ = c.run(&ctx, None, &db, &doc! {"drop" => coll}, &[]);

        // Every BSON type, written from record values and read back.
        let oid = ObjectId::parse("65a1b2c3d4e5f60718293a4b").unwrap();
        let rec = map(vec![
            ("_id", Value::Int(-1)),
            ("dec", Value::Decimal("-12.3400".into())),
            ("big", Value::Uint(1 << 63)),
            ("f", Value::Float(2.5)),
            ("s", s("héllo")),
            ("b", Value::Bytes(vec![0, 1, 2])),
            ("t", Value::Time(Time::utc(1_700_000_000, 123_000_000))),
            ("d", Value::Date(Date::new(2024, 2, 29))),
            ("j", Value::Json(r#"{"a":[1,"x",null]}"#.into())),
            ("arr", Value::Array(vec![Value::Bool(true), Value::Null])),
            ("oid", map(vec![("$oid", s(&oid.to_string()))])),
            (
                "ts",
                map(vec![(
                    "$timestamp",
                    map(vec![("t", Value::Int(1_700_000_000)), ("i", Value::Int(3))]),
                )]),
            ),
            (
                "uuid",
                map(vec![(
                    "$binary",
                    map(vec![
                        ("base64", s("AAECAwQFBgcICQoLDA0ODw==")),
                        ("subType", s("04")),
                    ]),
                )]),
            ),
            (
                "re",
                map(vec![(
                    "$regularExpression",
                    map(vec![("pattern", s("^a")), ("options", s("i"))]),
                )]),
            ),
            ("min", map(vec![("$minKey", Value::Int(1))])),
            ("max", map(vec![("$maxKey", Value::Int(1))])),
            ("nan", map(vec![("$numberDecimal", s("NaN"))])),
        ]);
        let mut docs = vec![marshal_value(&rec).unwrap()];
        for i in 0..95i64 {
            docs.push(
                marshal(&doc! {"_id" => i, "n" => i as i32, "pad" => "x".repeat(i as usize)})
                    .unwrap(),
            );
        }
        let r = run_seqs(
            &c,
            &ctx,
            &db,
            &doc! {"insert" => coll, "ordered" => true},
            &[Sequence {
                id: "documents",
                docs: docs.iter().map(|d| Raw(d)).collect(),
            }],
        );
        assert_eq!(int_of(&r, "n"), 96, "inserted {}", Raw(&r));

        // The server sees the types the values stand for.
        for (field, typ) in [
            ("dec", "decimal"),
            ("big", "decimal"),
            ("t", "date"),
            ("d", "date"),
            ("j", "object"),
            ("oid", "objectId"),
            ("ts", "timestamp"),
            ("uuid", "binData"),
            ("re", "regex"),
            ("min", "minKey"),
            ("max", "maxKey"),
            ("nan", "decimal"),
            ("f", "double"),
            ("s", "string"),
            ("arr", "array"),
            ("b", "binData"),
        ] {
            let r = run(
                &c,
                &ctx,
                &db,
                &doc! {"count" => coll, "query" => doc!{field => doc!{"$type" => typ}}},
            );
            assert_eq!(int_of(&r, "n"), 1, "{field} is not a {typ}: {}", Raw(&r));
        }
        let mut cur = c
            .cursor(
                &ctx,
                None,
                &db,
                &doc! {
                    "aggregate" => coll,
                    "pipeline" => vec![
                        doc!{"$match" => doc!{"_id" => -1i32}},
                        doc!{"$project" => doc!{
                            "dec" => doc!{"$toString" => "$dec"},
                            "big" => doc!{"$toString" => "$big"},
                        }},
                    ],
                    "cursor" => doc!{},
                },
                CursorOptions::default(),
            )
            .unwrap();
        let got = cur.batch().next().unwrap().to_string();
        assert_eq!(
            got, r#"{"_id":-1,"dec":"-12.3400","big":"9223372036854775808"}"#,
            "as the server writes them"
        );
        cur.close(&ctx, None).unwrap();

        // Read back, the document is the record it was written from.
        let cur = c
            .cursor(
                &ctx,
                None,
                &db,
                &doc! {"find" => coll, "filter" => doc!{"_id" => -1i32}},
                CursorOptions::default(),
            )
            .unwrap();
        let back = cur.batch().next().unwrap().value().unwrap();
        drop(cur);
        // Dates come back as times, JSON as the document it held, a uint past int64 as a
        // decimal.
        let Value::Map(mut fields) = rec.clone() else {
            unreachable!()
        };
        for f in &mut fields {
            match f.name.as_str() {
                // 2024-02-29T00:00:00Z.
                "d" => f.value = Value::Time(Time::utc(1_709_164_800, 0)),
                "j" => {
                    f.value = map(vec![(
                        "a",
                        Value::Array(vec![Value::Int(1), s("x"), Value::Null]),
                    )]);
                }
                "big" => f.value = Value::Decimal("9223372036854775808".into()),
                _ => {}
            }
        }
        let want = Value::Map(fields);
        assert!(
            back == want,
            "read back:\n{}\nwant\n{}",
            plain(&back),
            plain(&want)
        );

        // A cursor in batches of 10 through getMore.
        let mut cur = c
            .cursor(
                &ctx,
                None,
                &db,
                &doc! {
                    "find" => coll,
                    "filter" => doc!{"_id" => doc!{"$gte" => 0i32}},
                    "sort" => doc!{"_id" => 1i32},
                    "batchSize" => 10i32,
                },
                CursorOptions {
                    batch_size: 10,
                    ..CursorOptions::default()
                },
            )
            .unwrap();
        let mut seen = 0i64;
        while let Some(d) = cur.next(&ctx, None).unwrap() {
            assert_eq!(int_of(d.0, "n"), seen, "document {seen} is {d}");
            seen += 1;
        }
        assert_eq!(seen, 95, "read {seen} of 95");
        // A cursor closed early is killed on the server.
        let mut cur = c
            .cursor(
                &ctx,
                None,
                &db,
                &doc! {"find" => coll, "batchSize" => 5i32},
                CursorOptions::default(),
            )
            .unwrap();
        let id = cur.id();
        let r = cur.close(&ctx, None);
        assert!(r.is_ok() && id != 0, "kill {id}: {r:?}");

        // A command cut by its deadline fails with it, and the client goes on.
        let r = c.run(
            &ctx,
            Some(Instant::now() + Duration::from_millis(300)),
            &db,
            &doc! {
                "find" => coll,
                "filter" => doc!{"$where" => "sleep(2000) || true"},
                "limit" => 1i32,
            },
            &[],
        );
        assert!(
            matches!(&r, Err(e) if e.is_deadline()),
            "deadline: {:?}",
            r.map(|b| Raw(&b).to_string())
        );
        run(&c, &ctx, &db, &doc! {"ping" => 1i32});

        // A wrong password is refused.
        let bad = client(&set.uri, |o| "wrong".clone_into(&mut o.password));
        let r = bad.run(&ctx, None, "admin", &doc! {"ping" => 1i32}, &[]);
        assert!(
            matches!(&r, Err(Error::Command(ce)) if ce.code == 18),
            "wrong password: {:?}",
            r.map(|b| Raw(&b).to_string())
        );
        bad.close();
        drop_db(&c, &ctx, &db);
        c.close();
    }
}

/// fit's `TestMongoTLS`.
#[test]
fn mongo_tls() {
    let (_serial, sets) = sets("mongo_tls");
    if sets.is_empty() {
        return;
    }
    let Some(ca) = crate::ca() else {
        crate::skip("mongo_tls", "AKIT_SYNC_MONGO_CA is not set");
        return;
    };
    for set in sets {
        eprintln!("{}", set.name);
        let ctx = guard(Duration::from_secs(2 * 60));
        let c = client(&set.uri, |o| {
            o.tls = Some(Tls {
                ca_file: ca.clone(),
                ..Tls::default()
            });
        });
        run(&c, &ctx, "admin", &doc! {"ping" => 1i32});
        c.close();
        // Without the CA the servers are not trusted: nothing is found.
        let c2 = client(&set.uri, |o| {
            o.tls = Some(Tls::default());
            o.server_selection_timeout = Duration::from_secs(1);
        });
        let r = c2.run(&ctx, None, "admin", &doc! {"ping" => 1i32}, &[]);
        let e = r.map(|b| Raw(&b).to_string()).unwrap_err().to_string();
        let l = e.to_lowercase();
        assert!(
            l.contains("certificate") || l.contains("issuer"),
            "untrusted: {e}"
        );
        c2.close();
    }
}

/// fit's `TestMongoFailover`: steps the primary down and checks that writes find the new one.
#[test]
fn mongo_failover() {
    let (_serial, sets) = sets("mongo_failover");
    for set in sets {
        eprintln!("{}", set.name);
        let ctx = guard(Duration::from_secs(5 * 60));
        let c = client(&set.uri, |o| {
            o.server_selection_timeout = Duration::from_secs(2 * 60);
        });
        let old = c.primary(&ctx, None).unwrap();
        let db = crate::db_name("failover", &set);
        let ins = |i: i64| {
            doc! {
                "insert" => "c",
                "documents" => A::from([Bson::from(doc!{"_id" => i})]),
                "writeConcern" => doc!{"w" => "majority"},
            }
        };
        run(&c, &ctx, &db, &ins(0));
        // The step down may cut the connection it was sent on, or its second sending find a
        // secondary: either answer will do.
        let r = c.run(
            &ctx,
            None,
            "admin",
            &doc! {"replSetStepDown" => 30i32, "secondaryCatchUpPeriodSecs" => 15i32},
            &[],
        );
        if let Err(e) = &r {
            assert!(is_net_error(e) || is_not_primary(e), "step down: {e}");
        }
        for i in 1.. {
            match c.run(&ctx, None, &db, &ins(i), &[]) {
                Ok(_) => break,
                Err(e) => {
                    assert!(!ctx.is_done(), "no write after the step down: {e}");
                    eprintln!("write {i}: {e}");
                    std::thread::sleep(Duration::from_millis(200));
                }
            }
        }
        let now = c.primary(&ctx, None).unwrap();
        assert_ne!(now, old, "the primary is still {old}");
        let r = run(&c, &ctx, &db, &doc! {"count" => "c"});
        assert!(int_of(&r, "n") >= 2, "count {}", Raw(&r));
        eprintln!("{}: primary {old} -> {now}", set.name);
        drop_db(&c, &ctx, &db);
        c.close();
    }
}
