//! fit's interop test of the sink (`test/sync/tsdb_test.go`: `TestTDengineConverges`), against
//! TDengine 3.3.6 (`tdengine/tdengine:3.3.6.0`, taosAdapter's REST port) as fit's
//! `test/sync/obs.sh` starts it.
//!
//! It is `#[ignore]`d, and runs with `cargo test -p akit-sync-tdengine -- --ignored` when the
//! environment names the server: `AKIT_SYNC_TDENGINE_URL` and `AKIT_SYNC_TDENGINE_PASSWORD`
//! (root's, `taosdata` when unset); without the URL it is skipped, unless
//! `AKIT_SYNC_INTEROP=required`, which fails it instead. It writes super tables of its own in
//! the database `fit_sync`, which it makes.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use akio_crypto::base64::STANDARD;
use akio_http::Method;
use akit_sync::{Ctx, Field, Op, Record, Registry, Sink, Time, Value, parse_plain};
use akit_sync_influxdb::rest::{self, Conn, Request};

use super::sink_conf;
use crate::TdengineSink;

fn nanos() -> u128 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}

/// fit's `tsRec`: a record of series `dev`, at second `sec`, with value `v`.
fn ts_rec(op: Op, dev: &str, sec: i64, v: Value) -> Arc<Record> {
    let row = Value::Map(vec![
        Field::new("dev", Value::String(dev.into())),
        Field::new("at", Value::Time(Time::utc(1_700_000_000 + sec, 0))),
        Field::new("v", v),
    ]);
    let mut r = Record::default();
    "x".clone_into(&mut r.namespace);
    r.op = Some(op);
    r.key = Value::Map(vec![
        Field::new("dev", Value::String(dev.into())),
        Field::new("sec", Value::Int(sec)),
    ]);
    r.after = row;
    Arc::new(r)
}

/// fit's `tsChanges`.
fn ts_changes() -> Vec<Arc<Record>> {
    let mut recs = Vec::new();
    for sec in 0..50 {
        for d in 0..4 {
            recs.push(ts_rec(Op::Insert, &format!("d{d}"), sec, Value::Int(sec)));
        }
    }
    for sec in (0..50).step_by(2) {
        for d in 0..4 {
            recs.push(ts_rec(
                Op::Update,
                &format!("d{d}"),
                sec,
                Value::Int(1000 + sec),
            ));
        }
    }
    recs
}

/// fit's `tsSum`.
fn ts_sum() -> f64 {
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

fn write(s: &dyn Sink, recs: &[Arc<Record>], size: usize) {
    for c in recs.chunks(size) {
        s.write(&Ctx::new(), c).unwrap();
    }
}

fn number(v: &Value) -> f64 {
    match v {
        Value::Int(n) => *n as f64,
        Value::Uint(n) => *n as f64,
        Value::Float(f) => *f,
        Value::Decimal(d) => d.parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

/// fit's `tdengine`: the server the test writes to.
struct Td {
    url: String,
    password: String,
    admin: Conn,
}

impl Td {
    fn new() -> Option<Td> {
        let url = match std::env::var("AKIT_SYNC_TDENGINE_URL") {
            Ok(v) if !v.is_empty() => v,
            _ => {
                assert!(
                    std::env::var("AKIT_SYNC_INTEROP").as_deref() != Ok("required"),
                    "AKIT_SYNC_TDENGINE_URL is not set"
                );
                eprintln!("AKIT_SYNC_TDENGINE_URL is not set: skipped");
                return None;
            }
        };
        let password = std::env::var("AKIT_SYNC_TDENGINE_PASSWORD")
            .ok()
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| "taosdata".into());
        let mut auth = String::from("Basic ");
        STANDARD.encode_to(format!("root:{password}").as_bytes(), &mut auth);
        let admin = Conn::new(
            &rest::Params {
                url: url.trim_end_matches('/').into(),
                timeout: Duration::from_secs(60),
                max_response_bytes: 16 << 20,
                headers: vec![("Authorization".into(), auth)],
                ..rest::Params::default()
            },
            None,
        )
        .unwrap();
        let td = Td {
            url,
            password,
            admin,
        };
        td.sql("CREATE DATABASE IF NOT EXISTS fit_sync PRECISION 'ms'");
        Some(td)
    }

    /// Runs `q` and returns its rows.
    fn sql(&self, q: &str) -> Vec<Value> {
        let resp = self
            .admin
            .send(
                &Ctx::new(),
                &Request::new(Method::Post, "/rest/sql").body(q.as_bytes().to_vec()),
            )
            .unwrap();
        let text = String::from_utf8_lossy(&resp.body).into_owned();
        let v = parse_plain(&text).unwrap_or_else(|e| panic!("{q}: {e}: {text}"));
        assert!(
            matches!(v.get("code"), Some(Value::Int(0))),
            "{q}: {} {text}",
            resp.status
        );
        v.get("data")
            .map(|d| d.elems().to_vec())
            .unwrap_or_default()
    }

    fn sink(&self, extra: &str) -> TdengineSink {
        let pw = self.password.clone();
        let env = move |name: &str| (name == "AKIT_TEST_TD_PASSWORD").then(|| pw.clone());
        let params = format!(
            r#"{{"url": "{}", "username": "root", "password_env": "AKIT_TEST_TD_PASSWORD", "database": "fit_sync", "tags": ["dev"], "time_field": "at", {extra}}}"#,
            self.url
        );
        TdengineSink::with_env(&sink_conf(&params).unwrap(), &Registry::standard(), &env).unwrap()
    }
}

/// Writes rows schemaless and by SQL, then the batch again: each subtable and timestamp is one
/// row, with its last value; a row of the wrong type fails for good at its record (fit's
/// `TestTDengineConverges`).
#[test]
#[ignore = "needs TDengine 3: AKIT_SYNC_TDENGINE_URL"]
fn tdengine_converges() {
    let Some(td) = Td::new() else { return };
    for mode in ["schemaless", "sql"] {
        let st = format!("akit_{mode}_{}", nanos());
        let mut extra = format!(r#""mode": "{mode}", "measurement": "{st}""#);
        if mode == "sql" {
            td.sql(&format!(
                "CREATE STABLE fit_sync.{st} (ts TIMESTAMP, at TIMESTAMP, v BIGINT) TAGS (dev NCHAR(16))"
            ));
            extra.push_str(&format!(r#", "subtable": "{st}_{{dev}}""#));
        }
        let mut s = td.sink(&extra);
        s.test(&Ctx::new()).unwrap();
        if mode == "schemaless" {
            // The schemaless columns: at as a string, of its text.
            extra.push_str(r#", "fields": ["v"]"#);
            s = td.sink(&extra);
        }
        let recs = ts_changes();
        write(&s, &recs, 37);
        write(&s, &recs[recs.len() / 2..], 23);
        write(&s, &recs, 101);
        let rows = td.sql(&format!("SELECT count(*), sum(v) FROM fit_sync.{st}"));
        assert_eq!(rows.len(), 1, "{mode}: {rows:?}");
        let row = rows[0].elems();
        assert!(
            (number(&row[0]) - 200.0).abs() < f64::EPSILON
                && (number(&row[1]) - ts_sum()).abs() < f64::EPSILON,
            "{mode}: {rows:?}"
        );
        let bad = [
            ts_rec(Op::Insert, "d0", 100, Value::Int(1)),
            ts_rec(Op::Insert, "d0", 101, Value::String("text".into())),
            ts_rec(Op::Insert, "d0", 102, Value::Int(2)),
        ];
        let err = s.write(&Ctx::new(), &bad).unwrap_err();
        assert_eq!((err.index, err.permanent), (Some(1), true), "{mode}: {err}");
    }
}
