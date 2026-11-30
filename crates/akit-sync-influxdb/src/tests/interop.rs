//! fit's interop tests of the sink (`test/sync/tsdb_test.go`: `TestInfluxDBConverges`,
//! `TestInfluxDBBadPoint`), against real servers as fit's `test/sync/obs.sh` starts them:
//! InfluxDB 2.7 (`influxdb:2.7`, an org and bucket `fit`, a token) and InfluxDB 3 Core
//! (`influxdb:3-core`, no authentication, objects in memory).
//!
//! They are `#[ignore]`d, and run with `cargo test -p akit-sync-influxdb -- --ignored` when the
//! environment names the servers: `AKIT_SYNC_INFLUX2_URL` and `AKIT_SYNC_INFLUX2_TOKEN`, and
//! `AKIT_SYNC_INFLUX3_URL`; a test whose server is unset is skipped, unless
//! `AKIT_SYNC_INTEROP=required`, which fails it instead. Each test writes measurements of its
//! own.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use akio_http::Method;
use akit_sync::{Ctx, Field, Op, Record, Registry, Sink, Time, Value, parse_plain};

use super::sink_conf;
use crate::InfluxSink;
use crate::rest::{self, Conn, Request, encode_query};

/// The variable `name`, or `None` (the test skips) when it is unset, unless the interop tests
/// are required.
pub(crate) fn server_env(name: &str) -> Option<String> {
    match std::env::var(name) {
        Ok(v) if !v.is_empty() => Some(v),
        _ => {
            assert!(
                std::env::var("AKIT_SYNC_INTEROP").as_deref() != Ok("required"),
                "{name} is not set"
            );
            eprintln!("{name} is not set: skipped");
            None
        }
    }
}

fn nanos() -> u128 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}

/// fit's `tsRec`: a record of series `dev`, at second `sec`, with value `v`.
pub(crate) fn ts_rec(ns: &str, op: Op, dev: &str, sec: i64, v: Value) -> Arc<Record> {
    let row = Value::Map(vec![
        Field::new("dev", Value::String(dev.into())),
        Field::new("at", Value::Time(Time::utc(1_700_000_000 + sec, 0))),
        Field::new("v", v),
    ]);
    let mut r = Record::default();
    ns.clone_into(&mut r.namespace);
    r.op = Some(op);
    r.key = Value::Map(vec![
        Field::new("dev", Value::String(dev.into())),
        Field::new("sec", Value::Int(sec)),
    ]);
    if op == Op::Delete {
        r.before = row;
    } else {
        r.after = row;
    }
    Arc::new(r)
}

/// fit's `tsChanges`: points of 4 series, 50 seconds each, some written over by updates: the
/// last value of each is 1000+sec for even seconds.
pub(crate) fn ts_changes(ns: &str) -> Vec<Arc<Record>> {
    let mut recs = Vec::new();
    for sec in 0..50 {
        for d in 0..4 {
            recs.push(ts_rec(
                ns,
                Op::Insert,
                &format!("d{d}"),
                sec,
                Value::Int(sec),
            ));
        }
    }
    for sec in (0..50).step_by(2) {
        for d in 0..4 {
            recs.push(ts_rec(
                ns,
                Op::Update,
                &format!("d{d}"),
                sec,
                Value::Int(1000 + sec),
            ));
        }
    }
    recs
}

/// fit's `tsSum`: the sum of the values [`ts_changes`] leaves.
pub(crate) fn ts_sum() -> f64 {
    (0..50)
        .map(|sec| {
            if sec % 2 == 0 {
                f64::from(4 * (1000 + sec))
            } else {
                f64::from(4 * sec)
            }
        })
        .sum()
}

/// fit's `write`: the records in batches of `size`.
pub(crate) fn write(s: &dyn Sink, recs: &[Arc<Record>], size: usize) {
    for c in recs.chunks(size) {
        s.write(&Ctx::new(), c).unwrap();
    }
}

/// A number of a JSON answer, an int or a float.
fn number(v: &Value) -> f64 {
    match v {
        Value::Int(n) => *n as f64,
        Value::Uint(n) => *n as f64,
        Value::Float(f) => *f,
        Value::Decimal(d) => d.parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

fn admin(url: &str, auth: Option<String>) -> Conn {
    Conn::new(
        &rest::Params {
            url: url.trim_end_matches('/').into(),
            timeout: Duration::from_secs(60),
            max_response_bytes: 16 << 20,
            headers: auth
                .map(|a| vec![("Authorization".to_owned(), a)])
                .unwrap_or_default(),
            ..rest::Params::default()
        },
        None,
    )
    .unwrap()
}

/// GETs `path?query` and returns the body, failing past 299 (fit's `httpDo`).
fn get(c: &Conn, path: &str, query: &str) -> Vec<u8> {
    let resp = c
        .send(&Ctx::new(), &Request::new(Method::Get, path).query(query))
        .unwrap();
    assert!(resp.status < 300, "{}", resp.error(path));
    resp.body
}

/// fit's `influxQL`: the first value of the first series' first row of an InfluxQL query.
fn influx_ql(c: &Conn, db: &str, q: &str) -> f64 {
    let b = get(c, "/query", &encode_query(&[("db", db), ("q", q)]));
    let v = parse_plain(std::str::from_utf8(&b).unwrap()).unwrap();
    let first = |v: &Value, k: &str| -> Option<Value> {
        let a = v.get(k)?;
        a.elems().first().cloned()
    };
    let Some(result) = first(&v, "results") else {
        return 0.0;
    };
    let Some(series) = first(&result, "series") else {
        return 0.0;
    };
    let Some(row) = first(&series, "values") else {
        return 0.0;
    };
    row.elems().get(1).map_or(0.0, number)
}

fn load(params: &str, token: Option<&str>) -> InfluxSink {
    let tok = token.map(str::to_owned);
    let env = move |name: &str| {
        if name == "AKIT_TEST_INFLUX_TOKEN" {
            tok.clone()
        } else {
            None
        }
    };
    InfluxSink::with_env(&sink_conf(params).unwrap(), &Registry::standard(), &env).unwrap()
}

/// Writes points through each API, then the whole batch again from its middle and from its
/// start: each series and time is one point, with its last value (fit's
/// `TestInfluxDBConverges`).
#[test]
#[ignore = "needs InfluxDB 2 and 3: AKIT_SYNC_INFLUX2_URL, AKIT_SYNC_INFLUX2_TOKEN, AKIT_SYNC_INFLUX3_URL"]
fn influxdb_converges() {
    if let (Some(u2), Some(tok)) = (
        server_env("AKIT_SYNC_INFLUX2_URL"),
        server_env("AKIT_SYNC_INFLUX2_TOKEN"),
    ) {
        let c2 = admin(&u2, Some(format!("Token {tok}")));
        for api in ["v2", "v1"] {
            let m = format!("akit_converge_{api}{}", nanos());
            let target = if api == "v2" {
                r#""org": "fit", "bucket": "fit""#
            } else {
                r#""database": "fit""#
            };
            let s = load(
                &format!(
                    r#"{{"url": "{u2}", "api": "{api}", "token_env": "AKIT_TEST_INFLUX_TOKEN", "tags": ["dev"], "time_field": "at", "precision": "s", "measurement": "{m}", {target}}}"#
                ),
                Some(&tok),
            );
            s.test(&Ctx::new()).unwrap();
            let recs = ts_changes("x");
            write(&s, &recs, 37);
            write(&s, &recs[recs.len() / 2..], 23);
            write(&s, &recs, 101);
            let n = influx_ql(&c2, "fit", &format!("SELECT count(v) FROM {m}"));
            assert!(
                (n - 200.0).abs() < f64::EPSILON,
                "{api}: {n} points, want 200"
            );
            let sum = influx_ql(&c2, "fit", &format!("SELECT sum(v) FROM {m}"));
            assert!(
                (sum - ts_sum()).abs() < f64::EPSILON,
                "{api}: the sum {sum}"
            );
        }
    }
    if let Some(u3) = server_env("AKIT_SYNC_INFLUX3_URL") {
        let m = format!("akit_converge_{}", nanos());
        let s = load(
            &format!(
                r#"{{"url": "{u3}", "api": "v3", "database": "fit", "tags": ["dev"], "time_field": "at", "measurement": "{m}"}}"#
            ),
            None,
        );
        let recs = ts_changes("x");
        write(&s, &recs, 37);
        write(&s, &recs, 101);
        s.test(&Ctx::new()).unwrap();
        let c3 = admin(&u3, None);
        let q = format!("SELECT count(*) AS n, sum(v) AS s FROM {m}");
        let b = get(
            &c3,
            "/api/v3/query_sql",
            &encode_query(&[("db", "fit"), ("q", &q), ("format", "json")]),
        );
        let text = String::from_utf8_lossy(&b).into_owned();
        let v = parse_plain(&text).unwrap();
        let rows = v.elems();
        assert_eq!(rows.len(), 1, "{text}");
        let n = rows[0].get("n").map_or(0.0, number);
        let sum = rows[0].get("s").map_or(0.0, number);
        assert!(
            (n - 200.0).abs() < f64::EPSILON && (sum - ts_sum()).abs() < f64::EPSILON,
            "{text}"
        );
    }
}

/// Writes a batch whose fifth point has a field of another type than the measurement's: it
/// fails for good, at its record, the others written (fit's `TestInfluxDBBadPoint`).
#[test]
#[ignore = "needs InfluxDB 2: AKIT_SYNC_INFLUX2_URL, AKIT_SYNC_INFLUX2_TOKEN"]
fn influxdb_bad_point() {
    let (Some(u2), Some(tok)) = (
        server_env("AKIT_SYNC_INFLUX2_URL"),
        server_env("AKIT_SYNC_INFLUX2_TOKEN"),
    ) else {
        return;
    };
    let c2 = admin(&u2, Some(format!("Token {tok}")));
    let m = format!("akit_bad_{}", nanos());
    let s = load(
        &format!(
            r#"{{"url": "{u2}", "org": "fit", "bucket": "fit", "token_env": "AKIT_TEST_INFLUX_TOKEN", "tags": ["dev"], "time_field": "at", "measurement": "{m}"}}"#
        ),
        Some(&tok),
    );
    let recs: Vec<_> = (0..10)
        .map(|i| {
            let v = if i == 4 {
                Value::String("not a number".into())
            } else {
                Value::Int(i)
            };
            ts_rec("x", Op::Insert, "d", i, v)
        })
        .collect();
    let err = s.write(&Ctx::new(), &recs).unwrap_err();
    assert_eq!((err.index, err.permanent), (Some(4), true), "{err}");
    s.write(&Ctx::new(), &recs[5..]).unwrap();
    let n = influx_ql(&c2, "fit", &format!("SELECT count(v) FROM {m}"));
    assert!((n - 9.0).abs() < f64::EPSILON, "{n} points, want 9");
}
