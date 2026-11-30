//! fit's interop tests (`test/sync/s3_test.go`), against real servers: MinIO and SeaweedFS's S3
//! gateway, as fit's `test/sync/run.sh` starts them (`pgsty/minio:RELEASE.2026-08-04T00-00-00Z`
//! and `chrislusf/seaweedfs:4.50`, each with an access key, over HTTP).
//!
//! They are `#[ignore]`d, and run with `cargo test -p akit-sync-s3 -- --ignored` when the
//! environment names the servers: `AKIT_SYNC_MINIO_URL`, `AKIT_SYNC_MINIO_ACCESS_KEY` and
//! `AKIT_SYNC_MINIO_SECRET_KEY`, and the same of `AKIT_SYNC_SEAWEED_`; a server whose URL is
//! unset is skipped, and with neither the tests are, unless `AKIT_SYNC_INTEROP=required`, which
//! fails instead. Each test makes a bucket of its own on each server.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use akio_http::Method;
use akit_sync::{Ctx, Field, Op, Record, Registry, Sink, Time, Value};

use super::{collect, sink_conf, source_conf, texts};
use crate::conn::Conn;
use crate::sigv4::Headers;
use crate::{S3Sink, S3Source};

/// A server the tests use, and the test's bucket on it.
struct Server {
    name: String,
    url: String,
    access: String,
    secret: String,
    bucket: String,
    admin: Conn,
}

fn servers(test: &str) -> Vec<Server> {
    let mut out = Vec::new();
    for name in ["MINIO", "SEAWEED"] {
        let var = |k: &str| std::env::var(format!("AKIT_SYNC_{name}_{k}")).unwrap_or_default();
        let url = var("URL");
        if url.is_empty() {
            assert!(
                std::env::var("AKIT_SYNC_INTEROP").as_deref() != Ok("required"),
                "AKIT_SYNC_{name}_URL is not set"
            );
            continue;
        }
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .subsec_nanos();
        let bucket = format!("akit-{}-{nanos}", test.replace('_', "-"));
        let (access, secret) = (var("ACCESS_KEY"), var("SECRET_KEY"));
        let p = akit_config::sync::S3Conn {
            endpoint: url.trim_end_matches('/').to_owned(),
            bucket: bucket.clone(),
            access_key_id: access.clone(),
            secret_access_key_env: "SECRET".into(),
            timeout: Duration::from_secs(60),
            ..Default::default()
        };
        let s2 = secret.clone();
        let admin = Conn::with_env(&p, None, &move |_| Some(s2.clone())).unwrap();
        admin
            .send(
                &Ctx::new(),
                Method::Put,
                "",
                &[],
                Headers::new(),
                Some(Vec::new()),
            )
            .unwrap_or_else(|e| panic!("making the bucket {bucket} on {name}: {e}"));
        out.push(Server {
            name: name.to_ascii_lowercase(),
            url,
            access,
            secret,
            bucket,
            admin,
        });
    }
    if out.is_empty() {
        eprintln!(
            "skipped: no S3, AKIT_SYNC_MINIO_URL and AKIT_SYNC_SEAWEED_URL are not set (fit's test/sync/run.sh starts them)"
        );
    }
    out
}

impl Server {
    fn params(&self, extra: &str) -> String {
        let mut p = format!(
            r#""endpoint": {:?}, "bucket": {:?}, "access_key_id": {:?}, "secret_access_key_env": "AKIT_TEST_SYNC_S3_SECRET""#,
            self.url, self.bucket, self.access
        );
        if !extra.is_empty() {
            p.push_str(", ");
            p.push_str(extra);
        }
        format!("{{{p}}}")
    }

    fn sink(&self, extra: &str) -> S3Sink {
        let s = self.secret.clone();
        S3Sink::with_env(
            &sink_conf(&self.params(extra)).unwrap(),
            &Registry::standard(),
            &move |_| Some(s.clone()),
        )
        .unwrap()
    }

    fn source(&self, extra: &str) -> S3Source {
        let s = self.secret.clone();
        S3Source::with_env(
            &source_conf(&self.params(extra)).unwrap(),
            &Registry::standard(),
            &move |_| Some(s.clone()),
        )
        .unwrap()
    }

    fn put(&self, key: &str, body: Vec<u8>) {
        self.admin
            .put(&Ctx::new(), key, "", body)
            .unwrap_or_else(|e| panic!("{}: PUT {key}: {e}", self.name));
    }

    /// The key and content of every object under `prefix`.
    fn objects(&self, prefix: &str) -> Vec<(String, Vec<u8>)> {
        let ctx = Ctx::new();
        let mut out = Vec::new();
        let mut token = String::new();
        loop {
            let (objs, next) = self.admin.list(&ctx, prefix, "", &token, 1000).unwrap();
            for o in objs {
                let p = self.admin.get(&ctx, &o.key, "", 0, o.size.max(1)).unwrap();
                out.push((o.key, p.data));
            }
            if next.is_empty() {
                return out;
            }
            token = next;
        }
    }
}

/// The n-th record of a stream of orders, committed at n seconds, its position n.
fn s3_rec(n: usize) -> Record {
    let mut r = Record::default();
    r.namespace = "shop/orders".into();
    r.op = Some(Op::Insert);
    let id = i64::try_from(n).unwrap();
    r.key = Value::Map(vec![Field::new("id", Value::Int(id))]);
    r.after = Value::Map(vec![
        Field::new("id", Value::Int(id)),
        Field::new("v", Value::String("x".repeat(n % 40))),
    ]);
    let base = akit_observe::time::days_from_civil(2026, 11, 8) * 86_400 + 10 * 3600;
    r.commit_time = Some(Time::utc(base + id, 0));
    r.position = Some(format!(r#"{{"n":{n}}}"#));
    r
}

fn gunzip(b: &[u8]) -> Vec<u8> {
    akio_deflate::decompress(akio_deflate::Format::Gzip, b, 1 << 30).unwrap()
}

/// A stream written in batches, then the same batches again, as a pipeline does after a crash
/// before its checkpoint: the same objects, with the same content; gzipped and not (fit's
/// `TestS3SinkReplay`).
#[test]
#[ignore = "needs S3: AKIT_SYNC_MINIO_URL and the like"]
fn s3_sink_replay() {
    for srv in servers("sink-replay") {
        for gz in [false, true] {
            let prefix = format!("gz{gz}/");
            let sink = srv.sink(&format!(
                r#""codec": {{"module": "json"}}, "gzip": {gz}, "max_object_bytes": 3000, "key": "{prefix}{{namespace}}/{{yyyy}}/{{mm}}/{{dd}}/{{hh}}/{{timestamp}}-{{position}}{{ext}}""#
            ));
            let recs: Vec<Arc<Record>> = (0..500).map(|n| Arc::new(s3_rec(n))).collect();
            let write = || {
                for c in recs.chunks(100) {
                    sink.write(&Ctx::new(), c).unwrap();
                }
            };
            write();
            let first = srv.objects(&prefix);
            write();
            let again = srv.objects(&prefix);
            assert!(
                first.len() >= 10 && again.len() == first.len(),
                "{}: {} objects, then {}",
                srv.name,
                first.len(),
                again.len()
            );
            let mut lines = Vec::new();
            for ((k, v), (k2, v2)) in first.iter().zip(&again) {
                assert_eq!(k, k2);
                assert_eq!(v, v2, "{k} changed when written again");
                assert!(
                    k.starts_with(&format!("{prefix}shop/orders/2026/11/08/10/20261108T10"))
                        && k.ends_with(".gz") == gz,
                    "the key {k}"
                );
                let body = if gz { gunzip(v) } else { v.clone() };
                let t = String::from_utf8(body).unwrap();
                lines.extend(t.trim().split('\n').map(str::to_owned));
            }
            assert_eq!(lines.len(), 500, "{}", srv.name);
            assert_eq!(lines[0], r#"{"id":0,"v":""}"#);
            assert_eq!(
                lines[499],
                format!(r#"{{"id":499,"v":"{}"}}"#, "x".repeat(499 % 40))
            );
        }
    }
}

/// Objects read in key order, in ranges, and resumed inside a plain object and a gzipped one
/// from a record's position (fit's `TestS3SourceResumes`).
#[test]
#[ignore = "needs S3: AKIT_SYNC_MINIO_URL and the like"]
fn s3_source_resumes() {
    for srv in servers("source-resumes") {
        let mut want = Vec::new();
        let mut put = |key: &str, from: usize, to: usize, gz: bool| {
            let mut b = Vec::new();
            for n in from..to {
                let line = format!("{key} line {n} {}", "y".repeat(n % 97));
                b.extend_from_slice(line.as_bytes());
                b.push(b'\n');
                want.push(line);
            }
            let body = if gz {
                akio_deflate::compress(akio_deflate::Format::Gzip, akio_deflate::Level::DEFAULT, &b)
            } else {
                b
            };
            srv.put(key, body);
        };
        put("in/2026-11-08/a.log", 0, 3000, false);
        put("in/2026-11-08/b.log.gz", 0, 3000, true);
        put("in/2026-11-09/c.log", 0, 10, false);
        srv.put("not-in/x.log", b"x\n".to_vec());
        let src = srv.source(r#""prefix": "in/", "range_bytes": 65536"#);
        let all = collect(&src, None, 0);
        assert_eq!(texts(&all), want, "{}", srv.name);
        for at in [1234, 4567, 5999] {
            let rest = collect(&src, all[at].position.as_deref(), 0);
            assert_eq!(
                texts(&rest),
                want[at + 1..],
                "{}: resumed after {at}",
                srv.name
            );
        }
        // Read a part, then resume from the last record read.
        let part = collect(&src, None, 4000);
        let rest = collect(&src, part[part.len() - 1].position.as_deref(), 0);
        let mut got = texts(&part);
        got.extend(texts(&rest));
        assert_eq!(got, want, "{}: in two runs", srv.name);
    }
}

/// Records written with the sink and read back with the source, as lines (fit's
/// `TestS3RoundTrip`).
#[test]
#[ignore = "needs S3: AKIT_SYNC_MINIO_URL and the like"]
fn s3_round_trip() {
    for srv in servers("round-trip") {
        let sink = srv.sink(r#""gzip": true, "max_object_bytes": 10000"#);
        let mut want = Vec::new();
        let recs: Vec<Arc<Record>> = (0..2000)
            .map(|n| {
                let mut r = s3_rec(n);
                let line = format!("order {n}");
                r.after = Value::Map(vec![Field::new("line", Value::String(line.clone()))]);
                want.push(line);
                Arc::new(r)
            })
            .collect();
        for c in recs.chunks(250) {
            sink.write(&Ctx::new(), c).unwrap();
        }
        let src = srv.source(r#""prefix": "shop/""#);
        assert_eq!(texts(&collect(&src, None, 0)), want, "{}", srv.name);
    }
}

/// A batch of 4 MB written as one object, a body sent in pieces as the connection drains, and
/// read back in ranges (fit's `TestS3LargeObject`).
#[test]
#[ignore = "needs S3: AKIT_SYNC_MINIO_URL and the like"]
fn s3_large_object() {
    for srv in servers("large-object") {
        let sink = srv.sink("");
        let recs: Vec<Arc<Record>> = (0..40_000)
            .map(|n| {
                let mut r = s3_rec(n);
                r.namespace = "big".into();
                r.after = Value::Map(vec![Field::new(
                    "line",
                    Value::String(format!("{n:08} {}", "z".repeat(90))),
                )]);
                Arc::new(r)
            })
            .collect();
        sink.write(&Ctx::new(), &recs).unwrap();
        let src = srv.source(r#""prefix": "big/", "range_bytes": 1048576"#);
        let got = collect(&src, None, 0);
        assert_eq!(got.len(), recs.len(), "{}", srv.name);
        assert_eq!(
            super::line_of(&got[39_999]),
            super::line_of(&recs[39_999]),
            "{}",
            srv.name
        );
        sink.test(&Ctx::new()).unwrap();
        src.test(&Ctx::new()).unwrap();
    }
}
