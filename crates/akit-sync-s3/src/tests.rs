//! fit's `sync/s3` tests (`sigv4_test.go`, `s3_test.go`, `edges_test.go`, `cover_test.go`),
//! ported against a bucket kept in memory behind a stand-in server on a port of 127.0.0.1
//! ([`fake`]) that checks every request's signature; the TLS options against an akio TLS server
//! ([`tls`]); fit's interop tests (`test/sync/s3_test.go`), which need a real server,
//! `#[ignore]`d ([`interop`]).
//!
//! Every wait has a deadline: the stand-in's connections time out, a run is stopped by its emit
//! or by a condition the stand-in sees, and the source's polling waits on a clock the test moves.
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::type_complexity
)]

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use akit_config::sync::{S3Sink as SinkConf, S3Source as SourceConf, SinkModule};
use akit_sync::{
    Clock, Codec, Ctx, Field, Op, Options, Record, Registry, Run, Sink, Source as _, Stopped, Time,
    Value, WriteError, run_pipeline, text_of,
};

use super::{S3Sink, S3Source, register};
use crate::conn::{Error, S3Error, parse_listing};
use crate::sigv4::{
    EMPTY_SHA256, Headers, Signer, Target, canonical_query, encode_query, escape, header,
    payload_hash, set_header,
};
use crate::sink::{Object, position_token};
use crate::source::Position;
use crate::times::{http_date, parse_http_date, parse_rfc3339};
use fake::{Fake, Resp, s3_error};

mod fake;
mod interop;
mod tls;

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The tests' environment: Rust's `set_var` is `unsafe`, which akit forbids, so the secrets are
/// read from this instead of the process's.
pub(crate) fn env(name: &str) -> Option<String> {
    match name {
        "AKIT_TEST_S3_SECRET" => Some("secret".into()),
        "AKIT_TEST_S3_TOKEN" => Some("tok".into()),
        "AKIT_TEST_S3_EMPTY" => Some(String::new()),
        _ => None,
    }
}

/// A directory of the test's own, removed when it is dropped.
pub(crate) struct TempDir(pub(crate) std::path::PathBuf);

impl TempDir {
    pub(crate) fn new() -> TempDir {
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "akit-sync-s3-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }

    pub(crate) fn join(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The test codec `s3test_counting` (fit's `countingCodec`): `len(line) % 3` records of a line,
/// with no key; a record whose line is `bad` fails to encode.
#[derive(Debug)]
struct Counting;

impl Codec for Counting {
    fn decode(&self, data: &[u8], emit: &mut dyn FnMut(Record)) -> Result<(), String> {
        for i in 0..data.len() % 3 {
            let mut r = Record::default();
            r.op = Some(Op::Message);
            r.after = Value::Map(vec![Field::new(
                "line",
                Value::String(format!("{}#{i}", String::from_utf8_lossy(data))),
            )]);
            emit(r);
        }
        Ok(())
    }

    fn encode(&self, b: &mut Vec<u8>, recs: &[Arc<Record>]) -> Result<(), String> {
        let n = b.len();
        for r in recs {
            let t = line_of(r);
            if t == "bad" {
                b.truncate(n);
                return Err("a bad line".into());
            }
            b.extend_from_slice(t.as_bytes());
            b.push(b'\n');
        }
        Ok(())
    }
}

pub(crate) fn registry() -> Registry {
    Registry::standard().codec("s3test_counting", |_| {
        Ok(Arc::new(Counting) as Arc<dyn Codec>)
    })
}

pub(crate) fn sink_conf(params: &str) -> Result<SinkConf, String> {
    let s = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}}, "sinks": [{{"name": "s", "sink": {{"module": "s3", "params": {params}}}}}]}}]}}}}"#
        ),
        None,
    )
    .map_err(|e| e.to_string())?
    .sync
    .unwrap();
    match &s.pipelines[0].sinks[0].sink {
        SinkModule::S3(c) => Ok((**c).clone()),
        other => panic!("{other:?}"),
    }
}

pub(crate) fn source_conf(params: &str) -> Result<SourceConf, String> {
    let s = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "s3", "params": {params}}}, "sinks": [{{"name": "s", "sink": {{"module": "memory"}}}}]}}]}}}}"#
        ),
        None,
    )
    .map_err(|e| e.to_string())?
    .sync
    .unwrap();
    match &s.pipelines[0].source {
        akit_config::sync::Source::S3(c) => Ok((**c).clone()),
        other => panic!("{other:?}"),
    }
}

/// The sink of `params`, or the config's or the load's error (fit's `loadModule`).
pub(crate) fn load_sink(params: &str) -> Result<S3Sink, String> {
    S3Sink::with_env(&sink_conf(params)?, &registry(), &env)
}

pub(crate) fn load_source(params: &str) -> Result<S3Source, String> {
    S3Source::with_env(&source_conf(params)?, &registry(), &env)
}

fn secs(d: u32, n: i64) -> i64 {
    akit_observe::time::days_from_civil(2026, 11, d) * 86_400 + n
}

/// The n-th record of a stream: a line, committed at n seconds past 2026-11-08, its position n
/// (fit's `line`).
pub(crate) fn line(n: usize) -> Record {
    let mut r = Record::default();
    r.namespace = "app/web".into();
    r.op = Some(Op::Message);
    r.after = Value::Map(vec![Field::new("line", Value::String(format!("line {n}")))]);
    r.commit_time = Some(Time::utc(secs(8, i64::try_from(n).unwrap()), 0));
    r.position = Some(format!(r#"{{"n":{n}}}"#));
    r
}

pub(crate) fn lines(from: usize, to: usize) -> Vec<Arc<Record>> {
    (from..to).map(|n| Arc::new(line(n))).collect()
}

pub(crate) fn line_of(r: &Record) -> String {
    r.after
        .get("line")
        .map(|v| String::from_utf8_lossy(&text_of(v)).into_owned())
        .unwrap_or_default()
}

pub(crate) fn texts(recs: &[Record]) -> Vec<String> {
    recs.iter().map(line_of).collect()
}

/// Runs `src` from `from` in mode once until it has emitted `n` records (all of them when `n`
/// is 0), and returns them, or the run's error.
pub(crate) fn try_collect(
    src: &S3Source,
    from: Option<&str>,
    n: usize,
) -> Result<Vec<Record>, String> {
    let got = Mutex::new(Vec::new());
    let emit = |r: Record| {
        let mut g = lock(&got);
        g.push(r);
        if n > 0 && g.len() == n {
            return Err(Stopped);
        }
        Ok(())
    };
    let res = src.run(
        &Ctx::new(),
        &Run::new(from.map(str::to_owned), true, "p", &emit),
    );
    let recs = got.into_inner().unwrap_or_else(PoisonError::into_inner);
    match res {
        Ok(()) => Ok(recs),
        Err(e) if n > 0 && recs.len() == n && e == Stopped.to_string() => Ok(recs),
        Err(e) => Err(e),
    }
}

pub(crate) fn collect(src: &S3Source, from: Option<&str>, n: usize) -> Vec<Record> {
    try_collect(src, from, n).unwrap()
}

fn run_err(src: &S3Source, from: Option<&str>) -> String {
    let emit = |_: Record| Ok(());
    src.run(
        &Ctx::new(),
        &Run::new(from.map(str::to_owned), true, "p", &emit),
    )
    .unwrap_err()
}

fn pos(key: &str, offset: i64, end: bool) -> String {
    Position {
        key: key.into(),
        offset,
        end,
    }
    .to_json()
}

fn gz(b: &[u8]) -> Vec<u8> {
    akio_deflate::compress(akio_deflate::Format::Gzip, akio_deflate::Level::DEFAULT, b)
}

fn gunzip(b: &[u8]) -> Vec<u8> {
    akio_deflate::decompress(akio_deflate::Format::Gzip, b, 1 << 30).unwrap()
}

// ---- sigv4_test.go

/// The examples of AWS's "Signature Calculations for the Authorization Header: Transferring
/// Payload in a Single Chunk", whose signatures they give (fit's `TestSignAWSExamples`).
#[test]
fn sign_aws_examples() {
    let s = Signer::new(
        "AKIAIOSFODNN7EXAMPLE",
        "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
        "",
        "us-east-1",
        "s3",
    );
    let at = akit_observe::time::days_from_civil(2013, 5, 24) * 86_400;
    let welcome = payload_hash(b"Welcome to Amazon S3.");
    let cases: [(&str, &str, &str, &str, &[(&str, &str)], &str, &str, &str); 4] = [
        (
            "GET Object",
            "GET",
            "/test.txt",
            "",
            &[("Range", "bytes=0-9")],
            EMPTY_SHA256,
            "host;range;x-amz-content-sha256;x-amz-date",
            "f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41",
        ),
        (
            "PUT Object",
            "PUT",
            "/test$file.text",
            "",
            &[
                ("Date", "Fri, 24 May 2013 00:00:00 GMT"),
                ("X-Amz-Storage-Class", "REDUCED_REDUNDANCY"),
            ],
            &welcome,
            "date;host;x-amz-content-sha256;x-amz-date;x-amz-storage-class",
            "98ad721746da40c64f1a55b78f14c238d841ea1380cd77a1b5971af0ece108bd",
        ),
        (
            "GET Bucket Lifecycle",
            "GET",
            "/",
            "lifecycle",
            &[],
            EMPTY_SHA256,
            "host;x-amz-content-sha256;x-amz-date",
            "fea454ca298b7da1c68078a5d1bdbfbbe0d65c699e0f91ac7a200a0136783543",
        ),
        (
            "Get Bucket (List Objects)",
            "GET",
            "/",
            "max-keys=2&prefix=J",
            &[],
            EMPTY_SHA256,
            "host;x-amz-content-sha256;x-amz-date",
            "34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7",
        ),
    ];
    for (name, method, path, query, hs, payload, signed, sig) in cases {
        let mut h = Headers::new();
        let mut extra = Vec::new();
        for (k, v) in hs {
            set_header(&mut h, k, v);
            if *k == "Range" || *k == "Date" {
                extra.push(k.to_ascii_lowercase());
            }
        }
        let extra: Vec<&str> = extra.iter().map(String::as_str).collect();
        let path = escape(path, false);
        let t = Target {
            method,
            path: &path,
            query,
            host: "examplebucket.s3.amazonaws.com",
        };
        s.sign_with(&t, &mut h, payload, at, &extra);
        let auth = header(&h, "Authorization");
        assert!(
            auth.contains(&format!("SignedHeaders={signed},"))
                && auth.ends_with(&format!("Signature={sig}")),
            "{name}: {auth}, want headers {signed} and signature {sig}"
        );
        assert!(auth.starts_with(
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request"
        ));
    }
    // A session token is sent, and signed.
    let s = Signer::new("AK", "S", "tok", "us-east-1", "s3");
    let mut h = Headers::new();
    let t = Target {
        method: "GET",
        path: "/",
        query: "",
        host: "h",
    };
    s.sign(&t, &mut h, EMPTY_SHA256, at);
    assert_eq!(header(&h, "X-Amz-Security-Token"), "tok");
    assert!(header(&h, "Authorization").contains("x-amz-security-token"));
}

#[test]
fn escapes() {
    for (input, want) in [
        ("a/b c~d", "a/b%20c~d"),
        ("logs/2026+x=1&é", "logs/2026%2Bx%3D1%26%C3%A9"),
    ] {
        assert_eq!(escape(input, false), want, "{input}");
    }
    assert_eq!(escape("a/b", true), "a%2Fb");
    assert_eq!(
        canonical_query(&encode_query(&[("prefix", "a b/"), ("list-type", "2")])),
        "list-type=2&prefix=a%20b%2F"
    );
    // fit's TestCanonicalQueryOdd.
    assert_eq!(canonical_query("b=%zz&&a"), "a=&b=%25zz");
    assert_eq!(
        S3Error {
            status: 500,
            code: String::new(),
            message: "m".into()
        }
        .to_string(),
        "S3 answered 500: m"
    );
}

// ---- s3_test.go

#[test]
fn provision_refuses() {
    for (params, want) in [
        (r#"{"bucket": "B!"}"#, "bucket"),
        (r#"{"bucket": "logs", "endpoint": "ftp://h"}"#, "endpoint"),
        (
            r#"{"bucket": "logs", "endpoint": "http://h/path"}"#,
            "endpoint",
        ),
        (
            r#"{"bucket": "logs", "access_key_id": "AK"}"#,
            "go together",
        ),
        (
            r#"{"bucket": "logs", "access_key_id": "AK", "secret_access_key_env": "AKIT_TEST_S3_UNSET"}"#,
            "not set",
        ),
        (
            r#"{"bucket": "logs", "access_key_id": "AK", "secret_access_key_env": "AKIT_TEST_S3_EMPTY"}"#,
            "not set",
        ),
        (r#"{"bucket": "a.b", "addressing": "virtual"}"#, "dot"),
        (
            r#"{"bucket": "logs", "key": "{namespace}/{date}"}"#,
            "{position}",
        ),
        (
            r#"{"bucket": "logs", "key": "{position}/{nope}"}"#,
            "{nope}",
        ),
        (r#"{"bucket": "logs", "key": "{position"}"#, "not closed"),
        // TestProvisionRefusesMore.
        (r#"{"bucket": "logs", "region": "eu west"}"#, "region"),
        (
            r#"{"bucket": "logs", "session_token_env": "AKIT_TEST_S3_SECRET"}"#,
            "needs access_key_id",
        ),
        (
            r#"{"bucket": "logs", "access_key_id": "A/B", "secret_access_key_env": "AKIT_TEST_S3_SECRET"}"#,
            "no '/'",
        ),
        (
            r#"{"bucket": "logs", "access_key_id": "AK", "secret_access_key_env": "1X"}"#,
            "environment variable's name",
        ),
        (
            r#"{"bucket": "logs", "ca_file": "/nonexistent/akit-none.pem"}"#,
            "akit-none.pem",
        ),
        (
            r#"{"bucket": "logs", "key": "a}{position}"}"#,
            "a } with no {",
        ),
        (
            r#"{"bucket": "logs", "key": "{position}}"}"#,
            "a } with no {",
        ),
        (r#"{"bucket": "logs", "codec": {"module": "nope"}}"#, "nope"),
    ] {
        let err = load_sink(params).unwrap_err();
        assert!(err.contains(want), "{params}: {err}, want {want:?}");
    }
    let dir = TempDir::new();
    let not_pem = dir.join("x.pem");
    std::fs::write(&not_pem, "no").unwrap();
    let err = load_sink(&format!(r#"{{"bucket": "logs", "ca_file": {not_pem:?}}}"#)).unwrap_err();
    assert!(err.contains("no PEM"), "{err}");
    for (params, want) in [
        (r#"{"bucket": "B"}"#, "bucket"),
        (r#"{"bucket": "logs", "codec": {"module": "nope"}}"#, "nope"),
    ] {
        let err = load_source(params).unwrap_err();
        assert!(err.contains(want), "{params}: {err}");
    }
}

#[test]
fn object_urls() {
    let s = load_sink(r#"{"bucket": "logs", "region": "eu-west-1"}"#).unwrap();
    assert_eq!(
        s.conn().url_of("a b/c", &[]),
        "https://logs.s3.eu-west-1.amazonaws.com/a%20b/c"
    );
    let s = load_sink(r#"{"bucket": "logs", "endpoint": "http://minio:9000"}"#).unwrap();
    assert_eq!(s.conn().url_of("x+y", &[]), "http://minio:9000/logs/x%2By");
    assert_eq!(s.conn().url_of("", &[]), "http://minio:9000/logs");
    assert_eq!(
        s.conn()
            .url_of("", &[("prefix", "a b"), ("list-type", "2")]),
        "http://minio:9000/logs?list-type=2&prefix=a%20b"
    );
    let s = load_sink(
        r#"{"bucket": "logs", "endpoint": "http://minio:9000", "addressing": "virtual"}"#,
    )
    .unwrap();
    assert_eq!(s.conn().url_of("k", &[]), "http://logs.minio:9000/k");
    assert_eq!(s.conn().url_of("", &[]), "http://logs.minio:9000/");
}

/// A batch written twice, as a pipeline does when it crashes after the write and before the
/// checkpoint: the same objects, with the same content (fit's `TestSinkWrittenTwice`).
#[test]
fn sink_written_twice() {
    let f = Fake::new();
    let s = load_sink(&f.params(r#""max_object_bytes": 100"#)).unwrap();
    let batch = lines(0, 20);
    s.write(&Ctx::new(), &batch).unwrap();
    let first = f.keys();
    assert!(
        first.len() >= 2,
        "max_object_bytes made {} objects",
        first.len()
    );
    let mut all = Vec::new();
    let mut content = Vec::new();
    for k in &first {
        let b = f.object(k).unwrap();
        assert!(
            k.starts_with("app/web/2026-11-08/20261108T0000")
                && k.ends_with(".txt")
                && b.len() <= 100,
            "object {k}, {} bytes",
            b.len()
        );
        let t = String::from_utf8(b.clone()).unwrap();
        all.extend(t.trim().split('\n').map(str::to_owned));
        content.push(b);
    }
    assert_eq!(all.len(), 20);
    assert_eq!((all[0].as_str(), all[19].as_str()), ("line 0", "line 19"));
    s.write(&Ctx::new(), &batch).unwrap();
    assert_eq!(f.keys(), first);
    for (k, c) in first.iter().zip(&content) {
        assert_eq!(&f.object(k).unwrap(), c, "{k} changed");
    }
    assert_eq!(lock(&f.st).types[&first[0]], "text/plain; charset=utf-8");
}

/// The second object of a batch failing: the records of the first are written, which the error
/// says (fit's `TestSinkPartial`).
#[test]
fn sink_partial() {
    let f = Fake::new();
    let s = load_sink(
        &f.params(r#""max_object_bytes": 50, "codec": {"module": "json"}, "gzip": true"#),
    )
    .unwrap();
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = Arc::clone(&n);
    lock(&f.st).fail_put = Some(Box::new(move |_| n2.fetch_add(1, Ordering::SeqCst) == 1));
    let err = s.write(&Ctx::new(), &lines(0, 10)).unwrap_err();
    let idx = err.index.unwrap();
    assert!(idx > 0 && !err.permanent, "{err}");
    let keys = f.keys();
    assert_eq!(keys.len(), 1, "{keys:?}");
    assert!(keys[0].ends_with(".jsonl.gz"));
    assert_eq!(lock(&f.st).types[&keys[0]], "application/gzip");
    let b = String::from_utf8(gunzip(&f.object(&keys[0]).unwrap())).unwrap();
    assert_eq!(b.matches('\n').count(), idx, "{b}");
    assert!(b.starts_with(r#"{"line":"line 0"}"#), "{b}");
    lock(&f.st).fail_put = None;
    s.write(&Ctx::new(), &lines(idx, 10)).unwrap();
}

struct FixedClock(SystemTime);

impl Clock for FixedClock {
    fn now(&self) -> SystemTime {
        self.0
    }

    fn wait(&self, _: Duration, stop: &Ctx) -> bool {
        !stop.is_done()
    }
}

/// An object starts at each namespace when the key names it; objects of records without
/// positions are named by the nearest one (fit's `TestSinkNamespaces`).
#[test]
fn sink_namespaces() {
    let f = Fake::new();
    let at = SystemTime::UNIX_EPOCH
        + Duration::from_secs(
            u64::try_from(
                akit_observe::time::days_from_civil(2030, 1, 2) * 86_400 + 3 * 3600 + 4 * 60 + 5,
            )
            .unwrap(),
        );
    let s = load_sink(&f.params(""))
        .unwrap()
        .with_clock(Arc::new(FixedClock(at)));
    let mut recs: Vec<Record> = (0..6).map(line).collect();
    recs[3].namespace = "/var/log/x".into();
    recs[4].namespace = "/var/log/x".into();
    recs[3].position = None;
    recs[3].commit_time = None;
    let batch: Vec<Arc<Record>> = recs.into_iter().map(Arc::new).collect();
    s.write(&Ctx::new(), &batch).unwrap();
    let keys = f.keys();
    assert_eq!(keys.len(), 3, "{keys:?}");
    assert!(
        keys[2].starts_with("var/log/x/2030-01-02/20300102T030405.000000000Z-"),
        "{keys:?}"
    );
    let a = position_token(&batch, 3, b"");
    assert_ne!(a, position_token(&batch, 4, b""));
    assert_eq!(a, position_token(&batch, 3, b""));
    let none = vec![Arc::new(Record::default()), Arc::new(Record::default())];
    assert_ne!(
        position_token(&none, 0, b"a"),
        position_token(&none, 0, b"b"),
        "objects without positions are named by their lines"
    );
    // A first record with an origin names the object, at whatever position.
    let mut o = (*batch[3]).clone();
    o.origin = akit_sync::Origin {
        stream: "orders".into(),
        n: [0, 42, 0, 0],
    };
    let b = position_token(&[Arc::new(o.clone())], 0, b"");
    o.position = Some(r#"{"elsewhere":1}"#.into());
    assert_ne!(b, a);
    assert_eq!(b, position_token(&[Arc::new(o)], 0, b""));
}

/// The token is fit's: 20 hex digits of SHA-256 over the namespace, a 0, and the position and
/// how far (fit's bytes, fixed here).
#[test]
fn position_token_is_fits() {
    let batch = lines(0, 3);
    let mut input = b"app/web\0".to_vec();
    input.extend_from_slice(br#"{"n":1}+0"#);
    let want: String = akio_crypto::hash::Sha256::digest(&input)
        .iter()
        .take(10)
        .map(|c| format!("{c:02x}"))
        .collect();
    assert_eq!(position_token(&batch, 1, b""), want);
    let o = Object {
        lo: 1,
        hi: 2,
        data: Vec::new(),
    };
    assert_eq!((o.lo, o.hi), (1, 2));
}

/// Objects read in key order, in small ranges, resumed inside an object, a plain one and a
/// gzipped one, from the position of a record read (fit's `TestSourceResumes`).
#[test]
fn source_resumes() {
    let f = Fake::new();
    f.put("in/a.log", b"a1\na2\r\na3\n");
    f.put("in/b.log.gz", &gz(b"g1\ng2\ng3\ng4"));
    f.put("in/c/", b"");
    f.put("in/d.log", b"d1\n\nd3\n");
    f.put("other/x.log", b"x\n");
    let src = load_source(&f.params(r#""prefix": "in/", "range_bytes": 3"#)).unwrap();
    let all = collect(&src, None, 0);
    let want = ["a1", "a2", "a3", "g1", "g2", "g3", "g4", "d1", "", "d3"];
    assert_eq!(texts(&all), want);
    assert_eq!(all[0].namespace, "in/a.log");
    assert_eq!(all[0].source, "s3");
    assert!(all[0].commit_time.is_some());
    assert_eq!(
        all[1]
            .key
            .get("offset")
            .map(|v| String::from_utf8_lossy(&text_of(v)).into_owned()),
        Some("3".into())
    );
    assert_eq!(
        all[2].position.as_deref(),
        Some(pos("in/a.log", 10, true).as_str())
    );
    assert_eq!(
        all[2].position.as_deref(),
        Some(r#"{"key":"in/a.log","offset":10,"end":true}"#)
    );
    for i in 1..all.len() {
        let rest = collect(&src, all[i - 1].position.as_deref(), 0);
        assert_eq!(texts(&rest), want[i..], "resumed after {i}");
    }
    // start_after, and a long line cut.
    f.put("in/e.log", format!("{}\nz\n", "y".repeat(50)).as_bytes());
    let src = load_source(&f.params(
        r#""prefix": "in/", "start_after": "in/d.log", "max_line_bytes": 10, "range_bytes": 7"#,
    ))
    .unwrap();
    assert_eq!(texts(&collect(&src, None, 0)), ["y".repeat(10), "z".into()]);
    assert_eq!(src.lines_cut(), 1);
}

/// A clock whose waits end when the test ticks it (or the run is stopped): each tick lets one
/// wait through, whether it comes before the wait or during it.
#[derive(Default)]
struct TickClock {
    permits: Mutex<u64>,
    cv: Condvar,
    waits: AtomicUsize,
}

impl TickClock {
    fn tick(&self) {
        *lock(&self.permits) += 1;
        self.cv.notify_all();
    }
}

impl Clock for TickClock {
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }

    fn wait(&self, _: Duration, stop: &Ctx) -> bool {
        self.waits.fetch_add(1, Ordering::SeqCst);
        let mut g = lock(&self.permits);
        let until = std::time::Instant::now() + Duration::from_secs(60);
        while *g == 0 && !stop.is_done() && std::time::Instant::now() < until {
            g = self
                .cv
                .wait_timeout(g, Duration::from_millis(50))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        if *g > 0 {
            *g -= 1;
        }
        !stop.is_done()
    }
}

/// A stream lists again for keys past the last (fit's `TestSourcePolls`).
#[test]
fn source_polls() {
    let f = Fake::new();
    f.put("p/1", b"one\n");
    let clock = Arc::new(TickClock::default());
    let src = Arc::new(
        load_source(&f.params(r#""prefix": "p/", "poll_interval": "10ms""#))
            .unwrap()
            .with_clock(Arc::clone(&clock) as Arc<dyn Clock>),
    );
    let (tx, rx) = mpsc::channel();
    let ctx = Ctx::new();
    let (c2, s2) = (ctx.clone(), Arc::clone(&src));
    let h = std::thread::spawn(move || {
        let tx = Mutex::new(tx);
        let emit = |r: Record| {
            let _ = lock(&tx).send(line_of(&r));
            Ok(())
        };
        s2.run(&c2, &Run::new(None, false, "p", &emit))
    });
    assert_eq!(rx.recv_timeout(Duration::from_secs(60)).unwrap(), "one");
    f.put("p/0", b"before\n"); // before the last key: not seen
    f.put("p/2", b"two\n");
    clock.tick();
    assert_eq!(rx.recv_timeout(Duration::from_secs(60)).unwrap(), "two");
    ctx.cancel();
    clock.tick();
    assert_eq!(h.join().unwrap(), Err(Stopped.to_string()));
    assert!(rx.try_recv().is_err());
    assert!(clock.waits.load(Ordering::SeqCst) >= 2);
}

/// Records written with the sink and read back with the source: the same lines, in order (fit's
/// `TestRoundTrip`).
#[test]
fn round_trip() {
    let f = Fake::new();
    let sink = load_sink(&f.params(r#""gzip": true, "max_object_bytes": 64"#)).unwrap();
    let batch = lines(0, 30);
    sink.write(&Ctx::new(), &batch[..13]).unwrap();
    sink.write(&Ctx::new(), &batch[13..]).unwrap();
    let src = load_source(&f.params(r#""prefix": "app/""#)).unwrap();
    let want: Vec<String> = batch.iter().map(|r| line_of(r)).collect();
    assert_eq!(texts(&collect(&src, None, 0)), want);
}

// ---- edges_test.go

/// Each of a key's date placeholders is the first record's commit time in UTC, text after the
/// last placeholder is kept, and the csv codec names the objects .csv and writes the rows'
/// values (fit's `TestSinkKeyAndCSV`).
#[test]
fn sink_key_and_csv() {
    let f = Fake::new();
    let s = load_sink(&f.params(
        r#""key": "{namespace}/{yyyy}/{mm}/{dd}/{hh}/{position}{ext}.part", "codec": {"module": "csv", "params": {"columns": ["line"]}}"#,
    ))
    .unwrap();
    let mut r = line(7);
    r.commit_time = Some(Time::utc(secs(13, 13 * 3600 + 7), 0));
    s.write(&Ctx::new(), &[Arc::new(r)]).unwrap();
    let keys = f.keys();
    assert_eq!(keys.len(), 1);
    let k = &keys[0];
    let hex = k
        .strip_prefix("app/web/2026/11/13/13/")
        .and_then(|r| r.strip_suffix(".csv.part"))
        .unwrap_or_else(|| panic!("{k}"));
    assert!(
        hex.len() == 20 && hex.bytes().all(|c| c.is_ascii_hexdigit()),
        "{k}"
    );
    assert_eq!(
        String::from_utf8(f.object(k).unwrap()).unwrap().trim(),
        "line 7"
    );
}

// ---- cover_test.go

/// A server's errors, a connection refused, a context ended, a key too long and a record the
/// codec fails on (fit's `TestSinkErrors`).
#[test]
fn sink_errors() {
    let f = Fake::new();
    let s = load_sink(&f.params("")).unwrap();
    f.hook(Some(Box::new(|_, _| {
        Some(Resp {
            status: 500,
            headers: Vec::new(),
            body: "x".repeat(3000).into_bytes(),
        })
    })));
    let err = s.write(&Ctx::new(), &lines(0, 2)).unwrap_err();
    assert!(
        err.index.is_none(),
        "a failure of the first object is the batch's"
    );
    assert!(
        err.error.starts_with("s3: S3 answered 500: x")
            && err.error.ends_with("...")
            && err.error.len() < 400,
        "{err}"
    );
    f.hook(None);
    let ctx = Ctx::new();
    ctx.cancel();
    assert_eq!(
        s.write(&ctx, &lines(0, 2)).unwrap_err().error,
        Stopped.to_string()
    );
    s.conn().put(&Ctx::new(), "empty", "", Vec::new()).unwrap();
    assert_eq!(f.object("empty"), Some(Vec::new()));

    let (closed, host) = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let a = l.local_addr().unwrap();
        (format!("http://{a}"), a.to_string())
    };
    let gone = load_sink(&format!(r#"{{"bucket": "logs", "endpoint": {closed:?}}}"#)).unwrap();
    let err = gone.write(&Ctx::new(), &lines(0, 1)).unwrap_err();
    assert!(err.error.contains(&host) && !err.permanent, "{err}");

    let too_long =
        load_sink(&f.params(&format!(r#""key": "{}{{position}}""#, "k".repeat(1100)))).unwrap();
    assert!(
        too_long
            .write(&Ctx::new(), &lines(0, 1))
            .unwrap_err()
            .permanent
    );

    let bad =
        load_sink(&f.params(r#""codec": {"module": "s3test_counting"}, "key": "bad/{position}""#))
            .unwrap();
    let mut recs: Vec<Record> = (0..3).map(line).collect();
    recs[0].position = None; // named by the position after it
    recs[1].after = Value::Map(vec![Field::new("line", Value::String("bad".into()))]);
    let batch: Vec<Arc<Record>> = recs.into_iter().map(Arc::new).collect();
    let err = bad.write(&Ctx::new(), &batch).unwrap_err();
    assert_eq!(err.index, Some(1), "{err}");
    assert!(err.permanent);
    let keys: Vec<String> = f
        .keys()
        .into_iter()
        .filter(|k| k.starts_with("bad/"))
        .collect();
    assert_eq!(keys.len(), 1);
    assert_eq!(f.object(&keys[0]).unwrap(), b"line 0\n");
    let err = bad.write(&Ctx::new(), &batch[1..2]).unwrap_err();
    assert_eq!(err.index, Some(0));
}

/// An object of a record without a commit time is named by the time of the write (fit's
/// `TestSinkClock`).
#[test]
fn sink_clock() {
    let f = Fake::new();
    let s = load_sink(&f.params(r#""key": "{yyyy}/{position}""#)).unwrap();
    let mut r = line(1);
    r.commit_time = None;
    s.write(&Ctx::new(), &[Arc::new(r)]).unwrap();
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let (y, _, _) = akit_observe::time::civil(i64::try_from(now).unwrap() / 86_400);
    let k = f.keys();
    assert!(k.len() == 1 && k[0].starts_with(&format!("{y}/")), "{k:?}");
}

/// An object gone between its listing and its reading is skipped, one changed fails the run, an
/// answer of the whole object to a range is read from the offset, and a range past the end is
/// the object's end (fit's `TestSourceObjectsChanging`).
#[test]
fn source_objects_changing() {
    let f = Fake::new();
    f.put("o/1.log", b"a\nb\n");
    f.put("o/2.log", b"c\n");
    f.put("o/3.log.gz", b"d\n");
    let src = load_source(&f.params(r#""prefix": "o/""#)).unwrap();
    f.hook(Some(Box::new(|r, key| {
        (r.method == "GET" && (key == "o/1.log" || key == "o/3.log.gz"))
            .then(|| s3_error(404, "NoSuchKey"))
    })));
    assert_eq!(texts(&collect(&src, None, 0)), ["c"]);
    f.hook(Some(Box::new(|r, key| {
        (r.method == "GET" && !key.is_empty()).then(|| s3_error(412, "PreconditionFailed"))
    })));
    let err = run_err(&src, None);
    assert!(
        err.contains("PreconditionFailed") && err.contains("o/1.log"),
        "{err}"
    );
    f.hook(None);
    lock(&f.st).objs.remove("o/3.log.gz");
    lock(&f.st).whole = true;
    assert_eq!(
        texts(&collect(&src, Some(&pos("o/1.log", 2, false)), 0)),
        ["b", "c"]
    );
    lock(&f.st).whole = false;
    assert_eq!(
        texts(&collect(&src, Some(&pos("o/1.log", 4, false)), 0)),
        ["c"]
    );
    // A range answered empty before the object's end.
    f.hook(Some(Box::new(|r, key| {
        (r.method == "GET" && key == "o/2.log").then(|| Resp {
            status: 206,
            headers: vec![("Content-Range".into(), "bytes 0-1/2".into())],
            body: Vec::new(),
        })
    })));
    let err = run_err(&src, Some(&pos("o/1.log", 4, true)));
    assert!(err.contains("empty"), "{err}");
}

/// A listing the server fails, one it answers badly, one truncated without a token, a server
/// that ignores start-after, and a checkpoint that is not the source's (fit's
/// `TestSourceListing`).
#[test]
fn source_listing() {
    let f = Fake::new();
    for i in 0..5 {
        f.put(&format!("l/{i}"), format!("{i}\n").as_bytes());
    }
    let src = load_source(&f.params(r#""prefix": "l/""#)).unwrap();
    for (body, want) in [
        ("<nope", "the listing"),
        (
            "<ListBucketResult><IsTruncated>true</IsTruncated></ListBucketResult>",
            "no continuation token",
        ),
    ] {
        f.hook(Some(Box::new(move |_, key| {
            key.is_empty().then(|| Resp {
                status: 200,
                headers: Vec::new(),
                body: body.as_bytes().to_vec(),
            })
        })));
        let err = run_err(&src, None);
        assert!(err.contains(want), "{err}, want {want:?}");
    }
    f.hook(Some(Box::new(|_, _| Some(s3_error(403, "AccessDenied")))));
    let err = run_err(&src, None);
    assert!(err.contains("AccessDenied"), "{err}");
    f.hook(None);
    let err = run_err(&src, Some(r#"{"offset": 3}"#));
    assert!(err.contains("not the source's"), "{err}");
    let err = run_err(&src, Some(r#"{"key": 3}"#));
    assert!(err.contains("not the source's"), "{err}");
    lock(&f.st).ignore_after = true;
    assert_eq!(
        texts(&collect(&src, Some(&pos("l/2", 0, true)), 0)),
        ["3", "4"]
    );
    lock(&f.st).ignore_after = false;
    // Pages of the listing, through its continuation tokens.
    for i in 5..1200 {
        lock(&f.st)
            .objs
            .insert(format!("l/{i:05}"), b"x\n".to_vec());
    }
    assert_eq!(collect(&src, None, 0).len(), 1200);
}

/// decompress gzip and none, a gzipped object that is not, one resumed past its end, and an
/// empty one (fit's `TestSourceGzip`).
#[test]
fn source_gzip() {
    let f = Fake::new();
    f.put("g/a", &gz(b"z1\nz2\n"));
    f.put("g/b", b"");
    let src = load_source(&f.params(r#""prefix": "g/", "decompress": "gzip""#)).unwrap();
    assert_eq!(texts(&collect(&src, None, 0)), ["z1", "z2"]);
    let err = run_err(&src, Some(&pos("g/a", 100, false)));
    assert!(err.contains("skipping to 100"), "{err}");
    f.put("g/c", b"plain\n");
    let err = run_err(&src, None);
    assert!(err.contains("g/c"), "{err}");
    let none = load_source(&f.params(r#""prefix": "g/c", "decompress": "none""#)).unwrap();
    assert_eq!(texts(&collect(&none, None, 0)), ["plain"]);
    // Two gzip members one after the other read as one stream, as Go's reader reads them.
    let mut two = gz(b"m1\n");
    two.extend(gz(b"m2\n"));
    f.put("g2/x.gz", &two);
    let src = load_source(&f.params(r#""prefix": "g2/", "range_bytes": 5"#)).unwrap();
    assert_eq!(texts(&collect(&src, None, 0)), ["m1", "m2"]);
    // A truncated member.
    let t = gz(b"m1\n");
    f.put("g3/x.gz", &t[..t.len() - 3]);
    let src = load_source(&f.params(r#""prefix": "g3/""#)).unwrap();
    let err = run_err(&src, None);
    assert!(err.contains("g3/x.gz"), "{err}");
}

/// A codec making several records of a line, or none, a line it fails on, an emit failing, and
/// a run stopped while reading (fit's `TestSourceRecords`).
#[test]
fn source_records() {
    let f = Fake::new();
    f.put("r/1", b"ab\nabc\na\n");
    let src = load_source(
        &f.params(r#""prefix": "r/", "codec": {"module": "s3test_counting"}, "namespace": "ns""#),
    )
    .unwrap();
    let all = collect(&src, None, 0);
    assert_eq!(texts(&all), ["ab#0", "ab#1", "a#0"]);
    assert!(all[0].position.is_none() && all[1].position.is_some());
    assert_eq!(all[1].namespace, "ns");
    assert_eq!(all[1].key.get("n"), Some(&Value::Int(1)));
    assert_eq!(
        all[1].position.as_deref(),
        Some(pos("r/1", 3, false).as_str())
    );
    assert_eq!(
        all[2].position.as_deref(),
        Some(pos("r/1", 9, true).as_str())
    );
    f.put("r/2", b"{\nnot json\n");
    let js = load_source(&f.params(r#""prefix": "r/2", "codec": {"module": "json"}"#)).unwrap();
    let got = collect(&js, None, 0);
    assert_eq!(got.len(), 2);
    assert!(
        got[1]
            .after
            .get("error")
            .is_some_and(|e| !e.text().is_empty())
    );
    assert_eq!(
        got[1].after.get("line"),
        Some(&Value::String("not json".into()))
    );
    for at in [1, 3] {
        let n = AtomicUsize::new(0);
        let emit = |_: Record| {
            if n.fetch_add(1, Ordering::SeqCst) + 1 == at {
                return Err(Stopped);
            }
            Ok(())
        };
        let err = src
            .run(&Ctx::new(), &Run::new(None, true, "p", &emit))
            .unwrap_err();
        assert_eq!(err, Stopped.to_string(), "at {at}");
    }
    let ctx = Ctx::new();
    let c2 = ctx.clone();
    f.hook(Some(Box::new(move |_, key| {
        (key == "r/1").then(|| {
            c2.cancel();
            s3_error(500, "InternalError")
        })
    })));
    let emit = |_: Record| Ok(());
    assert_eq!(
        src.run(&ctx, &Run::new(None, true, "p", &emit))
            .unwrap_err(),
        Stopped.to_string()
    );
    f.hook(Some(Box::new(|_, key| {
        (key == "r/1").then(|| s3_error(500, "InternalError"))
    })));
    let err = run_err(&src, None);
    assert!(err.contains("reading r/1"), "{err}");
}

/// The connection test lists one key, under the source's prefix; the sink passes an
/// AccessDenied, not a bad key or a missing bucket (fit's `TestConnTest`).
#[test]
fn conn_test() {
    let f = Fake::new();
    f.put("l/1", b"1\n");
    let sink = load_sink(&f.params("")).unwrap();
    let src = load_source(&f.params(r#""prefix": "l/""#)).unwrap();
    let queries = Arc::new(Mutex::new(Vec::new()));
    let q2 = Arc::clone(&queries);
    f.hook(Some(Box::new(move |r, _| {
        lock(&q2).push(format!("{} {}", r.param("prefix"), r.param("max-keys")));
        None
    })));
    sink.test(&Ctx::new()).unwrap();
    src.test(&Ctx::new()).unwrap();
    assert_eq!(*lock(&queries), [" 1", "l/ 1"]);
    for (code, sink_pass) in [("AccessDenied", true), ("InvalidAccessKeyId", false)] {
        f.hook(Some(Box::new(move |_, _| Some(s3_error(403, code)))));
        assert_eq!(sink.test(&Ctx::new()).is_ok(), sink_pass, "{code}");
        let err = src.test(&Ctx::new()).unwrap_err();
        assert!(err.contains(code), "{err}");
    }
    f.hook(None);
    lock(&f.st).bucket = "other".into();
    let err = sink.test(&Ctx::new()).unwrap_err();
    assert!(err.contains("NoSuchBucket"), "{err}");
}

// ---- akit's own

/// A body past the streamed size is written in pieces as the connection drains, and arrives
/// whole, its signature checked.
#[test]
fn large_object_streamed() {
    let f = Fake::new();
    let s = load_sink(&f.params(r#""key": "big/{position}""#)).unwrap();
    let recs: Vec<Arc<Record>> = (0..30_000)
        .map(|n| {
            let mut r = line(n);
            r.after = Value::Map(vec![Field::new(
                "line",
                Value::String(format!("{n:08} {}", "z".repeat(90))),
            )]);
            Arc::new(r)
        })
        .collect();
    s.write(&Ctx::new(), &recs).unwrap();
    let keys = f.keys();
    assert_eq!(keys.len(), 1);
    let b = f.object(&keys[0]).unwrap();
    assert_eq!(b.len(), 30_000 * 100);
    assert!(b.len() > crate::conn::STREAM_FROM);
    let src = load_source(&f.params(r#""prefix": "big/", "range_bytes": 1048576"#)).unwrap();
    let got = collect(&src, None, 0);
    assert_eq!(got.len(), 30_000);
    assert_eq!(line_of(&got[29_999]), line_of(&recs[29_999]));
}

/// The position is fit's bytes, Go's escaping, and reads as Go reads fit's struct.
#[test]
fn positions() {
    let p = Position {
        key: "a<b>&\"c\"é".into(),
        offset: 12,
        end: false,
    };
    assert_eq!(
        p.to_json(),
        r#"{"key":"a\u003cb\u003e\u0026\"c\"é","offset":12}"#
    );
    assert_eq!(Position::parse(&p.to_json()).unwrap(), p);
    assert_eq!(
        Position::parse(r#"{"KEY": "k", "Offset": 3, "end": true, "other": [1]}"#).unwrap(),
        Position {
            key: "k".into(),
            offset: 3,
            end: true
        }
    );
    assert_eq!(
        Position::parse(r#"{"key": "k", "offset": null}"#)
            .unwrap()
            .offset,
        0
    );
    for bad in [
        r#"{"offset": "3"}"#,
        r#"[1]"#,
        r#"{"key": "k", "end": 1}"#,
        "x",
    ] {
        assert!(Position::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn times() {
    let t = parse_rfc3339("2026-11-08T12:00:00.000Z").unwrap();
    assert_eq!((t.secs, t.nanos), (secs(8, 12 * 3600), 0));
    let t = parse_rfc3339("2026-11-08T12:00:00.5+01:00").unwrap();
    assert_eq!((t.secs, t.nanos), (secs(8, 11 * 3600), 500_000_000));
    for bad in [
        "2026-11-08",
        "2026-13-08T12:00:00Z",
        "2026-11-08T12:00:00",
        "2026-11-08T12:00:00.Z",
    ] {
        assert!(parse_rfc3339(bad).is_none(), "{bad}");
    }
    let t = Time::utc(secs(8, 12 * 3600), 0);
    assert_eq!(http_date(&t), "Sun, 08 Nov 2026 12:00:00 GMT");
    assert_eq!(parse_http_date("Sun, 08 Nov 2026 12:00:00 GMT"), Some(t));
    for bad in [
        "",
        "Sun, 08 Nov 2026 12:00:00 UTC",
        "08 Nov 2026 12:00:00 GMT",
        "Sun, 08 Foo 2026 12:00:00 GMT",
    ] {
        assert!(parse_http_date(bad).is_none(), "{bad}");
    }
}

#[test]
fn listings() {
    let (objs, next) = parse_listing(
        br#"<?xml version="1.0"?><!-- x --><ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><Name>b</Name><Contents><Key>a &amp; b&#x41;</Key><Size>3</Size><ETag>&quot;e&quot;</ETag><LastModified>2026-11-08T12:00:00.000Z</LastModified><Owner><ID>x</ID></Owner></Contents><Contents><Key><![CDATA[c<d]]></Key></Contents><IsTruncated>true</IsTruncated><NextContinuationToken>t</NextContinuationToken></ListBucketResult>"#,
    )
    .unwrap();
    assert_eq!(next, "t");
    assert_eq!(objs.len(), 2);
    assert_eq!(objs[0].key, "a & bA");
    assert_eq!((objs[0].size, objs[0].etag.as_str()), (3, "\"e\""));
    assert!(objs[0].last_modified.is_some());
    assert_eq!(objs[1].key, "c<d");
    let (objs, next) = parse_listing(b"<ListBucketResult><IsTruncated>false</IsTruncated><NextContinuationToken>t</NextContinuationToken></ListBucketResult>").unwrap();
    assert!(objs.is_empty() && next.is_empty());
    for bad in [
        &b"<a><b></a>"[..],
        b"<a></a><b/>",
        b"<a><Contents><Size>x</Size></Contents></a>",
        b"<a>&nope;</a>",
        b"",
        b"<a",
    ] {
        assert!(
            parse_listing(bad).is_err(),
            "{}",
            String::from_utf8_lossy(bad)
        );
    }
    let deep = format!("{}{}", "<a>".repeat(100), "</a>".repeat(100));
    assert!(parse_listing(deep.as_bytes()).is_err());
    let e = Error::Server(S3Error {
        status: 404,
        code: "NoSuchKey".into(),
        message: "m".into(),
    });
    assert!(e.is_status(404) && e.server().is_some());
    assert_eq!(e.to_string(), "S3 answered 404 NoSuchKey: m");
}

/// A pipeline writes through the registered sink, generate's records into the stand-in, and
/// reads them back through the registered source into memory. Unsigned: no access key, for a
/// public bucket.
#[test]
fn registered_in_a_pipeline() {
    let f = Fake::new();
    lock(&f.st).unsigned = true;
    let dir = TempDir::new();
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "mode": "once",
		"source": {{"module": "generate", "params": {{"records": 30}}}},
		"sinks": [{{"name": "s3", "sink": {{"module": "s3", "params": {{"endpoint": {:?}, "bucket": "logs", "codec": {{"module": "json"}}}}}}, "batch": {{"max_records": 10, "max_wait": "1m"}}}}]}},
		{{"name": "q", "mode": "once",
		"source": {{"module": "s3", "params": {{"endpoint": {:?}, "bucket": "logs", "codec": {{"module": "json"}}}}}},
		"sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": "akit-sync-s3-test"}}}}}}]}}]}}}}"#,
        dir.join("state"),
        f.url(),
        f.url()
    );
    let c = akit_config::from_json(&src, None).unwrap();
    let opts = || Options {
        registry: register(Registry::standard()),
        ..Options::default()
    };
    // Batches of ten close on their count, never on a wait a busy host could reach first (the
    // source's end closes the last): thirty records are three objects.
    let st = run_pipeline(c.sync.as_ref().unwrap(), "p", opts(), &Ctx::new()).unwrap();
    assert_eq!(st.state, "finished", "{st:?}");
    let keys = f.keys();
    assert_eq!(keys.len(), 3, "{keys:?}");
    assert!(keys.iter().all(|k| k.ends_with(".jsonl")));
    let st = run_pipeline(c.sync.as_ref().unwrap(), "q", opts(), &Ctx::new()).unwrap();
    assert_eq!(st.state, "finished", "{st:?}");
    let got = akit_sync::testconn::memory_store("akit-sync-s3-test").records();
    assert_eq!(got.len(), 30);
    assert!(got.iter().all(|r| r.source == "s3"));
    let _: Option<WriteError> = None;
}
