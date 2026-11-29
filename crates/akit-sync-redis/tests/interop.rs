//! Interop with real servers (fit's `test/sync/redis_test.go`): Redis 7 and Valkey 8 in Docker on
//! the benchmark host. Each test runs when `AKIT_SYNC_REDIS_ADDRS` names the servers
//! (`host:port,host:port`), and is skipped otherwise, as in CI.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::panic
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use akit_sync::{Ctx, Field, Op, Options, Point, Record, Registry, Runtime, Sink, Time, Value};

fn addrs() -> Vec<String> {
    std::env::var("AKIT_SYNC_REDIS_ADDRS")
        .unwrap_or_default()
        .split(',')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

fn sync_conf(json: &str) -> akit_config::sync::Sync {
    akit_config::from_json(json, None).unwrap().sync.unwrap()
}

/// A client of the test's own, for what the connectors wrote.
fn cmd(addr: &str, args: &[&str]) -> akit_sync_redis::resp::Reply {
    let c = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}},
                "sinks": [{{"name": "s", "sink": {{"module": "redis", "params": {{"address": "{addr}"}}}}}}]}}]}}}}"#
        ),
        None,
    )
    .unwrap();
    let akit_config::sync::SinkModule::Redis(s) = &c.sync.unwrap().pipelines[0].sinks[0].sink
    else {
        panic!()
    };
    let opts = akit_sync_redis::options(&s.conn).unwrap();
    let reg = Registry::standard();
    let dialer = akit_sync_redis::dialer(&s.conn, &reg).unwrap();
    let ctx = Ctx::new();
    let until = Instant::now() + Duration::from_secs(10);
    let t = dialer.dial(&ctx, until).unwrap();
    let mut c = akit_sync_redis::client::Client::handshake(t, &opts, &ctx, until).unwrap();
    c.run(&ctx, until, &akit_sync_redis::client::args(args))
        .unwrap()
}

fn unique(what: &str) -> String {
    format!("akit-{what}-{}-{}", std::process::id(), Time::now().nanos)
}

/// A stream copied into another through a pipeline killed at its crash points in turn, entry
/// IDs from the source's: the copy holds every entry once, in RESP3 and RESP2.
#[test]
fn copy_across_kills() {
    for addr in addrs() {
        for protocol in [3, 2] {
            let (src, dst) = (unique("src"), unique("dst"));
            const TOTAL: usize = 3000;
            for chunk in (0..TOTAL).collect::<Vec<_>>().chunks(500) {
                let mut args = vec!["EVAL".to_owned(), "for i = 1, #ARGV do redis.call('XADD', KEYS[1], '*', 'n', ARGV[i]) end return 1".to_owned(), "1".to_owned(), src.clone()];
                args.extend(chunk.iter().map(usize::to_string));
                let a: Vec<&str> = args.iter().map(String::as_str).collect();
                cmd(&addr, &a);
            }
            let dir = std::env::temp_dir().join(unique("state"));
            std::fs::create_dir_all(&dir).unwrap();
            let cfg = sync_conf(&format!(
                r#"{{"sync": {{"state_dir": {dir:?}, "pipelines": [{{"name": "p", "checkpoint_interval": "1ms",
                    "queue": {{"max_records": 100}},
                    "source": {{"module": "redis", "params": {{"address": "{addr}", "protocol": {protocol}, "streams": ["{src}"], "count": 37, "block": "50ms"}}}},
                    "sinks": [{{"name": "r", "batch": {{"max_records": 23, "max_wait": "1ms"}},
                        "sink": {{"module": "redis", "params": {{"address": "{addr}", "protocol": {protocol}, "stream": "{dst}", "entry_id": "key", "max_pipeline": 7}}}}}}]}}]}}}}"#,
                dir = dir.display().to_string()
            ));
            let options = |crash| Options {
                registry: akit_sync_redis::register(Registry::standard()),
                crash,
                log: Some(Arc::new(|_, _| {})),
                ..Options::default()
            };
            let len = |k: &str| match cmd(&addr, &["XLEN", k]) {
                akit_sync_redis::resp::Reply::Int(n) => usize::try_from(n).unwrap(),
                other => panic!("{other:?}"),
            };
            let mut kills = 0;
            for round in 0..12usize {
                if len(&dst) >= TOTAL {
                    break;
                }
                let at = Point::ALL[round % Point::ALL.len()];
                let nth = u32::try_from(1 + round * 37).unwrap();
                let seen = Arc::new(AtomicU32::new(0));
                let s2 = Arc::clone(&seen);
                let rt = Runtime::new(options(Some(Arc::new(move |_: &str, p: Point| {
                    p == at && s2.fetch_add(1, Ordering::SeqCst) + 1 == nth
                }))));
                rt.apply(Some(&cfg)).unwrap();
                std::thread::sleep(Duration::from_millis(100));
                rt.close(Duration::from_secs(10));
                if seen.load(Ordering::SeqCst) >= nth {
                    kills += 1;
                }
            }
            let rt = Runtime::new(options(None));
            rt.apply(Some(&cfg)).unwrap();
            let until = Instant::now() + Duration::from_secs(120);
            while len(&dst) < TOTAL && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(20));
            }
            rt.close(Duration::from_secs(10));
            let range = |k: &str| format!("{:?}", cmd(&addr, &["XRANGE", k, "-", "+"]));
            assert_eq!(len(&dst), TOTAL, "{addr} RESP{protocol}");
            assert_eq!(
                range(&src),
                range(&dst),
                "{addr} RESP{protocol}: the copy differs"
            );
            eprintln!("{addr} RESP{protocol}: {TOTAL} entries copied once across {kills} kills");
            cmd(&addr, &["DEL", &src, &dst]);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

/// Keys mode: a hash replaced whole, a TTL set, a delete removing the key, read back.
#[test]
fn keys() {
    for addr in addrs() {
        let ns = unique("k");
        let c = akit_config::from_json(
            &format!(
                r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}},
                "sinks": [{{"name": "s", "sink": {{"module": "redis", "params": {{"address": "{addr}", "mode": "keys", "value": "hash", "ttl": "1h"}}}}}}]}}]}}}}"#
            ),
            None,
        )
        .unwrap();
        let reg = akit_sync_redis::register(Registry::standard());
        let akit_config::sync::SinkModule::Redis(sc) = &c.sync.unwrap().pipelines[0].sinks[0].sink
        else {
            panic!()
        };
        let sink =
            akit_sync_redis::sink(sc.clone(), akit_sync_redis::dialer(&sc.conn, &reg).unwrap())
                .unwrap();
        let r = |op: Op, fields: Vec<(&str, Value)>| {
            let mut r = Record::default();
            r.namespace = ns.clone();
            r.op = Some(op);
            r.key = Value::Map(vec![Field::new("id", Value::Int(1))]);
            r.after = Value::Map(fields.into_iter().map(|(n, v)| Field::new(n, v)).collect());
            Arc::new(r)
        };
        let ctx = Ctx::new();
        sink.write(
            &ctx,
            &[r(
                Op::Insert,
                vec![("a", Value::Int(1)), ("b", Value::Int(2))],
            )],
        )
        .unwrap();
        sink.write(&ctx, &[r(Op::Update, vec![("a", Value::Int(3))])])
            .unwrap();
        let key = format!("{ns}:1");
        let all = format!("{:?}", cmd(&addr, &["HGETALL", &key]));
        assert!(all.contains("\"a\"") || all.contains("[97]"), "{all}");
        assert!(
            !all.contains("[98]") && !all.contains("\"b\""),
            "an old field stayed: {all}"
        );
        match cmd(&addr, &["PTTL", &key]) {
            akit_sync_redis::resp::Reply::Int(ms) => assert!(ms > 3_000_000, "{ms}"),
            other => panic!("{other:?}"),
        }
        let mut del = Record::default();
        del.namespace = ns.clone();
        del.op = Some(Op::Delete);
        del.key = Value::Map(vec![Field::new("id", Value::Int(1))]);
        sink.write(&ctx, &[Arc::new(del)]).unwrap();
        assert_eq!(
            cmd(&addr, &["EXISTS", &key]),
            akit_sync_redis::resp::Reply::Int(0)
        );
        eprintln!("{addr}: keys mode as fit's");
    }
}
