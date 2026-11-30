//! fit's `mongo_sink_test.go`: the sink `mongo` against the sets: changes written again from
//! earlier records converge; `generate`'s records through a pipeline killed at random points end
//! as a run without kills; a collection of every BSON type copied byte for byte; a validator's
//! refusal permanent; the connection test.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;

use akit_config::sync::MongoSink as Conf;
use akit_sync::{Field, Op, Options, Point, Record, Registry, Sink, Value, run_pipeline};
use akit_sync_mongo::doc;
use akit_sync_mongo::sink::MongoSink;
use akit_sync_mongo::wire::{
    A, Binary, Bson, Decimal128, ObjectId, Raw, Regex, Sequence, Timestamp, marshal,
};

use crate::{
    Rand, Set, TempDir, client, conn, conn_json, conn_sets, docs_raw, docs_text, drop_db, guard,
    registry, run, run_seqs, seed, sync_config,
};

/// The sink of `set`, the user in `username`, TLS when `tls`, its params changed by `edit`.
fn sink(set: &Set, tls: bool, edit: impl FnOnce(&mut Conf)) -> MongoSink {
    let mut c = Conf {
        conn: conn(set, true, tls),
        ..Conf::default()
    };
    edit(&mut c);
    MongoSink::new(&Registry::standard(), &c).unwrap()
}

fn map(fs: Vec<(&str, Value)>) -> Value {
    Value::Map(fs.into_iter().map(|(k, v)| Field::new(k, v)).collect())
}

/// A record of `op` on `namespace`.
fn record(namespace: &str, op: Op, key: Value, after: Value) -> Record {
    let mut r = Record::default();
    namespace.clone_into(&mut r.namespace);
    r.op = Some(op);
    r.key = key;
    r.after = after;
    r
}

/// fit's `TestMongoSinkConverges`: inserts, updates and deletes of 100 ids written in batches of
/// random sizes, each batch sometimes written again from an earlier record, as a replay after a
/// crash would: the collection ends as the changes leave it.
#[test]
fn mongo_sink_converges() {
    let (_serial, sets) = conn_sets("mongo_sink_converges");
    for set in sets {
        eprintln!("{}", set.name);
        let ctx = guard(Duration::from_secs(5 * 60));
        let c = client(&set.uri, |_| {});
        let db = crate::db_name("sink", &set);
        let coll = "converge";
        drop_db(&c, &ctx, &db);
        let s = sink(&set, false, |p| {
            "majority".clone_into(&mut p.write_concern);
            p.journal = true;
        });

        let seed = seed();
        eprintln!("seed {seed}");
        let mut rnd = Rand::new(seed);
        let mut want: BTreeMap<i64, String> = BTreeMap::new();
        let mut recs: Vec<Arc<Record>> = Vec::new();
        for n in 0..3000i64 {
            let id = rnd.below(100) as i64;
            let key = map(vec![("id", Value::Int(id))]);
            let row = map(vec![
                ("id", Value::Int(id)),
                ("n", Value::Int(n)),
                ("price", Value::Decimal(format!("{n}.{:02}", n % 100))),
            ]);
            let mut r = record(&format!("{db}.{coll}"), Op::Insert, key, Value::Null);
            if want.contains_key(&id) && rnd.below(4) == 0 {
                r.op = Some(Op::Delete);
                r.before = row;
                want.remove(&id);
            } else {
                r.op = Some(if want.contains_key(&id) {
                    Op::Update
                } else {
                    Op::Insert
                });
                r.after = row;
                want.insert(
                    id,
                    format!(
                        r#"{{"_id":{id},"id":{id},"n":{n},"price":{n}.{:02}}}"#,
                        n % 100
                    ),
                );
            }
            recs.push(Arc::new(r));
        }
        let mut i = 0;
        while i < recs.len() {
            let mut end = recs.len().min(i + 1 + rnd.below(200) as usize);
            s.write(&ctx, &recs[i..end]).unwrap();
            if rnd.below(3) == 0 {
                end = i.saturating_sub(rnd.below(300) as usize); // replayed from an earlier checkpoint
            }
            i = end;
        }
        let got = docs_raw(&c, &ctx, &db, coll);
        assert_eq!(got.len(), want.len(), "documents");
        for d in &got {
            let id = Raw(d).lookup("_id").and_then(|v| v.int()).unwrap();
            let d = Raw(d).to_string();
            assert_eq!(want.get(&id), Some(&d), "{d}");
        }
        drop_db(&c, &ctx, &db);
        c.close();
    }
}

/// fit's `TestMongoSinkAcrossKills`: `generate`'s records, of every type, run into a collection,
/// over TLS, the pipeline killed at random points and started again from its checkpoint: the
/// collection ends as one written without a kill.
#[test]
fn mongo_sink_across_kills() {
    let (_serial, sets) = conn_sets("mongo_sink_across_kills");
    for set in sets {
        eprintln!("{}", set.name);
        let ctx = guard(Duration::from_secs(5 * 60));
        let c = client(&set.uri, |_| {});
        let db = crate::db_name("sink_kill", &set);
        drop_db(&c, &ctx, &db);
        let params = conn_json(&conn(&set, true, true));
        let pipeline = |dir: &TempDir, coll: &str, rnd: &mut Rand| {
            let p = format!(
                r#"{{"name": "p", "mode": "once", "checkpoint_interval": "1ms",
                "queue": {{"max_records": {}}},
                "source": {{"module": "generate", "params": {{"records": 2000, "tx_size": {}}}}},
                "sinks": [{{"name": "m", "batch": {{"max_records": {}, "max_wait": "1ms"}},
                  "sink": {{"module": "mongo", "params": {params}, "database": {db:?}, "collection": {coll:?}}}}}}}]}}"#,
                20 + rnd.below(200),
                1 + rnd.below(9),
                1 + rnd.below(100),
            );
            sync_config(dir.path(), &p)
        };
        let seed = seed();
        eprintln!("seed {seed}");
        let mut rnd = Rand::new(seed);
        let opts = |crash: Option<akit_sync::CrashHook>| Options {
            registry: registry(),
            crash,
            ..Options::default()
        };
        let ref_dir = TempDir::new(&format!("sink-ref-{}", set.name));
        let st = run_pipeline(&pipeline(&ref_dir, "ref", &mut rnd), "p", opts(None), &ctx).unwrap();
        assert_eq!(st.state, "finished", "{st:?}");

        let dir = TempDir::new(&format!("sink-killed-{}", set.name));
        let cfg = pipeline(&dir, "killed", &mut rnd);
        let mut kills = 0;
        for _ in 0..12 {
            let at = Point::ALL[rnd.below(Point::ALL.len() as u64) as usize];
            let nth = 1 + rnd.below(30) as i32;
            let seen = Arc::new(AtomicI32::new(0));
            let st = run_pipeline(
                &cfg,
                "p",
                opts(Some(Arc::new(move |_, p| {
                    p == at && seen.fetch_add(1, Ordering::AcqRel) + 1 == nth
                }))),
                &ctx,
            )
            .unwrap();
            if st.state == "killed" {
                kills += 1;
            }
        }
        let st = run_pipeline(&cfg, "p", opts(None), &ctx).unwrap();
        assert!(st.state != "killed", "{st:?}");
        let (r, got) = (
            docs_text(&c, &ctx, &db, "ref"),
            docs_text(&c, &ctx, &db, "killed"),
        );
        assert!(
            !r.is_empty() && r == got,
            "{} documents after {kills} kills, {} without",
            got.len(),
            r.len()
        );
        eprintln!("{} documents across {kills} kills", got.len());
        drop_db(&c, &ctx, &db);
        c.close();
    }
}

/// fit's `TestMongoSinkFromMongo`: a collection of every BSON type copied to another, its
/// documents read as records with the key `_id`, written through the sink in batches, twice: the
/// copy holds the same documents, byte for byte. Then a document a validator refuses fails its
/// record for good, and the connection test passes.
#[test]
fn mongo_sink_from_mongo() {
    let (_serial, sets) = conn_sets("mongo_sink_from_mongo");
    for set in sets {
        eprintln!("{}", set.name);
        let ctx = guard(Duration::from_secs(5 * 60));
        let c = client(&set.uri, |_| {});
        let db = crate::db_name("sink_copy", &set);
        drop_db(&c, &ctx, &db);
        let oid = ObjectId::parse("65a1b2c3d4e5f60718293a4b").unwrap();
        let mut docs = Vec::new();
        for i in 0..300i64 {
            let id = match i % 3 {
                1 => Bson::from(format!("s-{i}")),
                2 => {
                    let mut o = oid;
                    o.0[11] = i as u8;
                    o.0[10] = (i >> 8) as u8;
                    Bson::from(o)
                }
                _ => Bson::from(i),
            };
            let d = doc! {
                "_id" => id,
                "n" => i,
                "f" => i as f64 / 3.0,
                "dec" => Decimal128::parse(&format!("{i}.10")).unwrap(),
                "t" => Bson::DateTime(1_700_000_000_000 + i),
                "b" => vec![i as u8, 0],
                "uuid" => Binary { subtype: 4, data: b"0123456789abcdef".to_vec() },
                "ts" => Timestamp { t: 1_700_000_000, i: i as u32 },
                "re" => Regex { pattern: "^a".into(), options: "i".into() },
                "sub" => doc!{"a" => A::from([
                    Bson::Int64(1), Bson::from("x"), Bson::Null, Bson::from(doc!{"deep" => true}),
                ])},
                "min" => Bson::MinKey,
                "max" => Bson::MaxKey,
                "null" => Bson::Null,
            };
            docs.push(marshal(&d).unwrap());
        }
        run_seqs(
            &c,
            &ctx,
            &db,
            &doc! {"insert" => "src"},
            &[Sequence {
                id: "documents",
                docs: docs.iter().map(|d| Raw(d)).collect(),
            }],
        );

        let s = sink(&set, true, |p| "dst".clone_into(&mut p.collection));
        let recs: Vec<Arc<Record>> = docs_raw(&c, &ctx, &db, "src")
            .iter()
            .map(|d| {
                let v = Raw(d).value().unwrap();
                let id = v.get("_id").cloned().unwrap();
                Arc::new(record(
                    &format!("{db}.src"),
                    Op::Insert,
                    map(vec![("_id", id)]),
                    v,
                ))
            })
            .collect();
        for _ in 0..2 {
            for b in recs.chunks(70) {
                s.write(&ctx, b).unwrap();
            }
        }
        let (src, dst) = (
            docs_raw(&c, &ctx, &db, "src"),
            docs_raw(&c, &ctx, &db, "dst"),
        );
        assert!(
            src.len() == 300 && dst.len() == 300,
            "{} documents copied of {}",
            dst.len(),
            src.len()
        );
        for (a, b) in src.iter().zip(&dst) {
            assert!(a == b, "copied as\n{}\nfrom\n{}", Raw(b), Raw(a));
        }
        // A document refused (a validator) fails its record for good.
        run(
            &c,
            &ctx,
            &db,
            &doc! {"collMod" => "dst", "validator" => doc!{"n" => doc!{"$lt" => 1000i64}}},
        );
        let bad = Arc::new(record(
            &format!("{db}.src"),
            Op::Update,
            recs[0].key.clone(),
            map(vec![("n", Value::Int(5000))]),
        ));
        let r = s.write(&ctx, &[Arc::clone(&recs[1]), bad, Arc::clone(&recs[2])]);
        assert!(
            matches!(&r, Err(e) if e.index == Some(1) && e.permanent),
            "a document the validator refuses: {r:?}"
        );
        s.test(&ctx).expect("the connection test");
        drop_db(&c, &ctx, &db);
        c.close();
    }
}
