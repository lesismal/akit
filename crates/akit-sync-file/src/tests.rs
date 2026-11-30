//! fit's `sync/file` tests, ported (I173): `source_test.go`, `edges_test.go`, `tail_test.go`
//! and `sink_test.go`. Time the source waits on (`close_after`, `scan_interval`) is a fake
//! clock the tests move on; every wait has a deadline and waits on a condition.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::indexing_slicing
)]

use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use akit_config::sync::{SinkModule, Source as SourceConf};
use akit_config::value::{Value as J, parse};
use akit_observe::Files;
use akit_sync::testconn::{generate_record, memory_store};
use akit_sync::{
    Codec, Ctx, Field, LineCodec, Op, Options, Point, Record, Registry, Run, Runtime, Sink, Source,
    Stopped, Time, Value, WriteError, check, read_checkpoint, text_of,
};

use super::{Clock, FileSink, FileSource, register};

/// The longest any test waits for anything.
const T: Duration = Duration::from_secs(60);

/// A directory of the test's own, removed when it is dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> TempDir {
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "akit-sync-file-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }

    fn join(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The test codec making two keyless records of each line (fit's `twice`).
struct Twice;

impl Codec for Twice {
    fn decode(&self, data: &[u8], emit: &mut dyn FnMut(Record)) -> Result<(), String> {
        for _ in 0..2 {
            LineCodec::default().decode(data, emit)?;
        }
        Ok(())
    }

    fn encode(&self, _b: &mut Vec<u8>, _recs: &[Arc<Record>]) -> Result<(), String> {
        Ok(())
    }
}

fn registry() -> Registry {
    register(Registry::standard())
        .codec("filetest_twice", |_| Ok(Arc::new(Twice) as Arc<dyn Codec>))
}

/// A config of `pipelines` in `state`, checked as `akit validate` checks it.
fn sync_config(state: &str, pipelines: &str) -> Result<akit_config::sync::Sync, String> {
    let src = format!(r#"{{"sync": {{"state_dir": {state:?}, "pipelines": [{pipelines}]}}}}"#);
    let c = akit_config::from_json(&src, None).map_err(|e| e.to_string())?;
    let s = c.sync.unwrap();
    check(Some(&s), &registry()).map_err(|e| e.to_string())?;
    Ok(s)
}

/// The config of a source `file` of `params`.
fn source_conf(params: &str) -> Result<akit_config::sync::FileSource, String> {
    let s = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "file", "params": {params}}}, "sinks": [{{"name": "s", "sink": {{"module": "memory"}}}}]}}]}}}}"#
        ),
        None,
    )
    .map_err(|e| e.to_string())?
    .sync
    .unwrap();
    match &s.pipelines[0].source {
        SourceConf::File(f) => Ok(f.clone()),
        other => panic!("{other:?}"),
    }
}

/// A clock the test moves on.
#[derive(Clone)]
struct FakeClock(Arc<AtomicI64>);

impl FakeClock {
    fn new() -> FakeClock {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        FakeClock(Arc::new(AtomicI64::new(now as i64)))
    }

    fn clock(&self) -> Clock {
        let n = Arc::clone(&self.0);
        Arc::new(move || UNIX_EPOCH + Duration::from_nanos(n.load(Ordering::SeqCst) as u64))
    }

    fn advance(&self, d: Duration) {
        self.0.fetch_add(d.as_nanos() as i64, Ordering::SeqCst);
    }
}

/// A source `file` of `params`, on the system's clock.
fn source(params: &str) -> FileSource {
    FileSource::new(&source_conf(params).unwrap(), &registry()).unwrap()
}

fn on(clock: &FakeClock, params: &str) -> FileSource {
    FileSource::with_clock(&source_conf(params).unwrap(), &registry(), clock.clock()).unwrap()
}

fn paths(p: &[&str]) -> String {
    format!(r#"{{"paths": {p:?}}}"#)
}

/// What a source emitted, and the last position.
#[derive(Default)]
struct Collector {
    m: Mutex<(Vec<Record>, Option<String>)>,
    cv: Condvar,
}

impl Collector {
    fn emit(&self, r: Record) {
        let mut g = self.m.lock().unwrap();
        if let Some(p) = &r.position {
            g.1 = Some(p.clone());
        }
        g.0.push(r);
        self.cv.notify_all();
    }

    fn recs(&self) -> Vec<Record> {
        self.m.lock().unwrap().0.clone()
    }

    fn last(&self) -> Option<String> {
        self.m.lock().unwrap().1.clone()
    }

    fn lines(&self) -> Vec<String> {
        self.recs().iter().map(line_of).collect()
    }

    /// Waits until `n` lines arrived, moving `clock` on by `step` between looks.
    fn wait_lines(&self, n: usize, clock: &FakeClock, step: Duration) {
        let until = Instant::now() + T;
        let mut g = self.m.lock().unwrap();
        while g.0.len() < n {
            assert!(
                Instant::now() < until,
                "{} lines, want {n}: {:?}",
                g.0.len(),
                g.0.iter().map(line_of).collect::<Vec<_>>()
            );
            g = self.cv.wait_timeout(g, Duration::from_millis(5)).unwrap().0;
            clock.advance(step);
        }
    }
}

fn line_of(r: &Record) -> String {
    r.after
        .get("line")
        .map(|v| String::from_utf8_lossy(&text_of(v)).into_owned())
        .unwrap_or_default()
}

fn key_part<'r>(r: &'r Record, name: &str) -> &'r Value {
    r.key.get(name).unwrap_or(&Value::Null)
}

/// Runs `s` over the files as they are, from `from`, once, and returns what it emitted.
fn once(s: &FileSource, from: Option<String>) -> Result<Arc<Collector>, String> {
    let c = Arc::new(Collector::default());
    let cc = Arc::clone(&c);
    let emit = move |r: Record| -> Result<(), Stopped> {
        cc.emit(r);
        Ok(())
    };
    s.run(&Ctx::new(), &Run::new(from, true, "p", &emit))?;
    Ok(c)
}

/// Runs `s` on a thread of its own until the returned stop is called.
fn stream(s: Arc<FileSource>, from: Option<String>) -> (Arc<Collector>, Stop) {
    let c = Arc::new(Collector::default());
    let ctx = Ctx::new();
    let (cc, cx) = (Arc::clone(&c), ctx.clone());
    let h = thread::spawn(move || {
        let emit = move |r: Record| -> Result<(), Stopped> {
            cc.emit(r);
            Ok(())
        };
        s.run(&cx, &Run::new(from, false, "p", &emit))
    });
    (c, Stop(ctx, Some(h)))
}

struct Stop(Ctx, Option<thread::JoinHandle<Result<(), String>>>);

impl Stop {
    fn stop(mut self) -> Result<(), String> {
        self.0.cancel();
        self.1.take().unwrap().join().unwrap()
    }
}

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.cancel();
        if let Some(h) = self.1.take() {
            let _ = h.join();
        }
    }
}

fn append(path: &str, data: &str) {
    let mut f = OpenOptions::new()
        .append(true)
        .create(true)
        .open(path)
        .unwrap();
    f.write_all(data.as_bytes()).unwrap();
}

fn fnv(b: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &c in b {
        h ^= u64::from(c);
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

// ---- source_test.go

/// fit's `TestOnceAndResume`.
#[test]
fn once_and_resume() {
    let dir = TempDir::new();
    let path = dir.join("a.log");
    append(&path, "one\r\ntwo\nthree"); // a last line without its newline ends the file in once
    let s = source(&paths(&[&dir.join("*.log")]));
    let c = once(&s, None).unwrap();
    assert_eq!(c.lines().join("|"), "one|two|three");
    let recs = c.recs();
    let r = &recs[1];
    assert_eq!(r.source, "file");
    assert_eq!(r.namespace, path);
    assert_eq!(r.op, Some(Op::Message));
    assert!(recs[0].position.is_none());
    assert!(recs[2].position.is_some());
    assert_eq!(key_part(r, "offset"), &Value::Int(5));
    append(&path, "\nfour\n");
    let c2 = once(&s, c.last()).unwrap();
    assert_eq!(c2.lines().join("|"), "|four", "resumed");
    // A truncated file, and one whose inode a new file took, start again.
    fs::write(&path, "new\n").unwrap();
    let c3 = once(&s, c2.last()).unwrap();
    assert_eq!(c3.lines().join("|"), "new", "truncated");
    assert_ne!(
        key_part(&recs[0], "file"),
        key_part(&c3.recs()[0], "file"),
        "the key names the file before and after its truncation alike"
    );
    fs::write(&path, "other content, longer\n").unwrap();
    assert_eq!(
        once(&s, c3.last()).unwrap().lines().join("|"),
        "other content, longer",
        "replaced"
    );
    assert!(
        once(&s, Some("{".into())).is_err(),
        "a bad checkpoint was taken"
    );
}

/// The position is fit's checkpoint, byte for byte: every file's device, inode, fingerprint
/// (FNV-1a of its head, in hex), path, offset and key (device, inode and the hash of the first
/// line); and a checkpoint fit wrote is read.
#[test]
fn position_is_fits() {
    let dir = TempDir::new();
    let path = dir.join("a.log");
    append(&path, "one\ntwo\n");
    let m = fs::metadata(&path).unwrap();
    let (dev, ino) = (m.dev(), m.ino());
    let s = source(&paths(&[&path]));
    let c = once(&s, None).unwrap();
    // Fixed by an independent FNV-1a: "one\ntwo\n" and "one".
    assert_eq!(fnv(b"one\ntwo\n"), 0x7b9c_7bc7_2169_cef7);
    assert_eq!(fnv(b"one"), 0x1a08_aa19_21ca_5caf);
    let want = format!(
        r#"{{"files":[{{"dev":{dev},"ino":{ino},"fp":"7b9c7bc72169cef7","fp_len":8,"path":{path:?},"off":8,"key":"{dev}:{ino}:1a08aa1921ca5caf"}}]}}"#
    );
    assert_eq!(c.last().unwrap(), want);
    assert_eq!(
        key_part(&c.recs()[0], "file"),
        &Value::String(format!("{dev}:{ino}:1a08aa1921ca5caf"))
    );
    // fit's own form of it, members in another order and a ghost, is read: nothing is read
    // again.
    append(&path, "three\n");
    let fits = format!(
        r#"{{"ghosts":[{{"fp":"ff","fp_len":3,"off":2,"key":"k"}}],"files":[{{"path":{path:?},"Dev":{dev},"ino":{ino},"fp":"7b9c7bc72169cef7","fp_len":8,"off":8,"key":"{dev}:{ino}:1a08aa1921ca5caf","unknown":1}}]}}"#
    );
    let c2 = once(&s, Some(fits)).unwrap();
    assert_eq!(c2.lines(), ["three"]);
    // Its fingerprint now covers its 14 bytes; the ghost no file matched is kept.
    assert_eq!(fnv(b"one\ntwo\nthree\n"), 0x5113_58c0_fa68_7d4d);
    let want = format!(
        r#"{{"files":[{{"dev":{dev},"ino":{ino},"fp":"511358c0fa687d4d","fp_len":14,"path":{path:?},"off":14,"key":"{dev}:{ino}:1a08aa1921ca5caf"}}],"ghosts":[{{"fp":"ff","fp_len":3,"off":2,"key":"k"}}]}}"#
    );
    assert_eq!(c2.last().unwrap(), want);
}

/// fit's `TestLongLinesAndMultiline`.
#[test]
fn long_lines_and_multiline() {
    let dir = TempDir::new();
    let path = dir.join("a.log");
    let long = "x".repeat(100);
    append(&path, &format!("short\n{long}\nok\n{long}{long}"));
    let s = source(&format!(r#"{{"paths": [{path:?}], "max_line_bytes": 16}}"#));
    let got = once(&s, None).unwrap().lines();
    assert_eq!(
        got.join("|"),
        format!("short|{}|ok|{}", &long[..16], &long[..16])
    );
    assert_eq!(s.lines_cut(), 2);

    let ml = dir.join("m.log");
    append(
        &ml,
        "head\nERR one\n  at a\n  at b\nERR two\nERR three\n  at c\n  at d\n  at e\n",
    );
    let s = source(&format!(
        r#"{{"paths": [{ml:?}], "multiline": {{"start": "^ERR", "max_lines": 3}}}}"#
    ));
    let c = once(&s, None).unwrap();
    assert_eq!(
        c.lines(),
        [
            "head",
            "ERR one\n  at a\n  at b",
            "ERR two",
            "ERR three\n  at c\n  at d",
            "  at e"
        ]
    );
    // Resuming from a position taken mid-event reads the event whole.
    append(&ml, "ERR four\n  at f\n");
    assert_eq!(once(&s, c.last()).unwrap().lines(), ["ERR four\n  at f"]);
    let cut = source(&format!(
        r#"{{"paths": [{ml:?}], "multiline": {{"start": "^ERR"}}, "max_line_bytes": 12}}"#
    ));
    let got = once(&cut, None).unwrap().lines();
    assert_eq!(got[1], "ERR one\n  at");
    assert!(cut.lines_cut() > 0);
}

/// fit's `TestCodecs`.
#[test]
fn codecs() {
    let dir = TempDir::new();
    let path = dir.join("a.json");
    append(&path, "{\"a\":1}\nnot json\n");
    let s = source(&format!(
        r#"{{"paths": [{path:?}], "codec": {{"module": "json"}}}}"#
    ));
    let c = once(&s, None).unwrap();
    let recs = c.recs();
    assert_eq!(recs[0].after.get("a"), Some(&Value::Int(1)));
    // A line the codec refuses is kept, with the error.
    assert!(!text_of(recs[1].after.get("error").unwrap()).is_empty());
    assert_eq!(c.lines()[1], "not json");
    for params in [
        r#"{"paths": ["[x"]}"#,
        r#"{"paths": ["a"], "multiline": {"start": "("}}"#,
        r#"{"paths": []}"#,
        r#"{"paths": ["a"], "max_line_bytes": 67108865}"#,
    ] {
        assert!(source_conf(params).is_err(), "{params} loaded");
    }
    let nope = source_conf(r#"{"paths": ["a"], "codec": {"module": "nope"}}"#).unwrap();
    assert!(FileSource::new(&nope, &registry()).is_err());
    // A module check, as akit validate makes it, says where.
    let err = sync_config(
        "x",
        r#"{"name": "p", "source": {"module": "file", "params": {"paths": ["a"], "codec": {"module": "nope"}}}, "sinks": [{"name": "s", "sink": {"module": "memory"}}]}"#,
    )
    .unwrap_err();
    assert!(err.contains("sync.pipelines[0].source.params"), "{err}");
    assert!(err.contains("no module \"nope\" in sync.codecs"), "{err}");
}

/// fit's `TestTenThousandFiles`: ten thousand files read with at most 64 open, and files gone
/// forgotten once missing for close_after.
#[test]
fn ten_thousand_files() {
    let dir = TempDir::new();
    const N: usize = 10_000;
    for i in 0..N {
        fs::write(
            dir.join(&format!("f{i:05}.log")),
            format!("file {i}\nend {i}\n"),
        )
        .unwrap();
    }
    let glob = dir.join("*.log");
    let s = source(&format!(r#"{{"paths": [{glob:?}], "max_open_files": 64}}"#));
    let c = once(&s, None).unwrap();
    assert_eq!(c.recs().len(), 2 * N);
    let p = s.peak_open();
    assert!(p > 0 && p <= 64, "{p} files were open at once");
    assert_eq!(files_in(&c.last().unwrap()).len(), N);
    // Files gone are forgotten, so the checkpoint stays bounded.
    for i in 0..N - 10 {
        fs::remove_file(dir.join(&format!("f{i:05}.log"))).unwrap();
    }
    let clock = FakeClock::new();
    let s = on(
        &clock,
        &format!(r#"{{"paths": [{glob:?}], "close_after": "1ms"}}"#),
    );
    let mut last = c.last();
    for want in [N, 10] {
        append(&dir.join("f09999.log"), "more\n");
        let c2 = once(&s, last).unwrap();
        assert_eq!(c2.recs().len(), 1);
        assert_eq!(files_in(&c2.last().unwrap()).len(), want);
        last = c2.last();
        clock.advance(Duration::from_millis(5));
    }
}

/// The files of a position: each one's key and offset.
fn files_in(pos: &str) -> Vec<(String, i64)> {
    let J::Object(top) = parse(pos).unwrap() else {
        panic!("{pos}")
    };
    let mut out = Vec::new();
    for (k, v) in top {
        if k != "files" {
            continue;
        }
        let J::Array(fs) = v else { panic!("{pos}") };
        for f in fs {
            let J::Object(ms) = f else { panic!("{pos}") };
            let mut key = String::new();
            let mut off = 0;
            for (k, v) in ms {
                match (k.as_str(), v) {
                    ("key", J::String(s)) => key = s,
                    ("off", J::Number(n)) => off = n.parse().unwrap(),
                    _ => {}
                }
            }
            out.push((key, off));
        }
    }
    out
}

/// fit's `TestPartialLineAndDeletion`: a partial line held until close_after, and a file
/// deleted while it is read finished.
#[test]
fn partial_line_and_deletion() {
    let dir = TempDir::new();
    let path = dir.join("a.log");
    let mut w = OpenOptions::new()
        .append(true)
        .create(true)
        .open(&path)
        .unwrap();
    w.write_all(b"first\npart").unwrap();
    let clock = FakeClock::new();
    let s = Arc::new(on(
        &clock,
        &format!(
            r#"{{"paths": [{path:?}], "scan_interval": "10ms", "poll_interval": "2ms", "close_after": "300ms"}}"#
        ),
    ));
    let (c, stop) = stream(Arc::clone(&s), None);
    let none = Duration::ZERO;
    c.wait_lines(1, &clock, none);
    w.write_all(b"ial\n").unwrap(); // ends before close_after
    c.wait_lines(2, &clock, none);
    w.write_all(b"late").unwrap();
    // Taken as it is once close_after passes.
    c.wait_lines(3, &clock, Duration::from_millis(50));
    assert_eq!(c.lines().join("|"), "first|partial|late");
    w.write_all(b"\nmore\n").unwrap();
    // The file, closed once idle for close_after, is opened again by a scan that finds it grown.
    c.wait_lines(5, &clock, Duration::from_millis(10));
    // Deleted while open: what is written to it after is still read.
    fs::remove_file(&path).unwrap();
    w.write_all(b"after delete\n").unwrap();
    c.wait_lines(6, &clock, none);
    assert_eq!(stop.stop().unwrap_err(), "context canceled");
    let got = c.lines();
    assert_eq!(
        (got[3].as_str(), got[4].as_str(), got[5].as_str()),
        ("", "more", "after delete")
    );
}

/// fit's `TestSameSizeNewContents`: a closed file's contents replaced by others of the same
/// size, as a new file taking a freed inode does on Linux, are read whole, under a key of their
/// own.
#[test]
fn same_size_new_contents() {
    let dir = TempDir::new();
    let path = dir.join("a.log");
    append(&path, "line 1\n");
    let clock = FakeClock::new();
    let s = Arc::new(on(
        &clock,
        &format!(
            r#"{{"paths": [{path:?}], "scan_interval": "10ms", "poll_interval": "2ms", "close_after": "30ms"}}"#
        ),
    ));
    let (c, _stop) = stream(Arc::clone(&s), None);
    c.wait_lines(1, &clock, Duration::ZERO);
    // Closed once idle for close_after.
    let until = Instant::now() + T;
    while s.open_files() > 0 {
        assert!(Instant::now() < until, "the file stays open");
        clock.advance(Duration::from_millis(10));
        let g = c.m.lock().unwrap();
        drop(c.cv.wait_timeout(g, Duration::from_millis(5)).unwrap());
    }
    fs::write(&path, "LINE 2\n").unwrap();
    c.wait_lines(2, &clock, Duration::from_millis(10));
    let recs = c.recs();
    assert_eq!(line_of(&recs[1]), "LINE 2");
    assert_ne!(recs[0].key, recs[1].key, "both contents have one key");
}

// ---- edges_test.go

/// fit's `TestMaxFiles`: files past max_files are not read.
#[test]
fn max_files() {
    let dir = TempDir::new();
    for n in ["a", "b", "c"] {
        append(&dir.join(&format!("{n}.log")), &format!("{n}1\n{n}2\n"));
    }
    let glob = dir.join("*.log");
    let s = source(&format!(r#"{{"paths": [{glob:?}], "max_files": 2}}"#));
    let got = once(&s, None).unwrap().lines();
    let files: HashSet<char> = got.iter().filter_map(|l| l.chars().next()).collect();
    assert_eq!((got.len(), files.len()), (4, 2), "{got:?}");
}

/// fit's `TestCodecRecordsKeyed`: the records a codec makes of one line, without keys of their
/// own, are keyed apart by their number in the line. (fit's "is not a codec" half has no twin:
/// a codec here is one by its type.)
#[test]
fn codec_records_keyed() {
    let dir = TempDir::new();
    let path = dir.join("a.log");
    append(&path, "one\n");
    let s = source(&format!(
        r#"{{"paths": [{path:?}], "codec": {{"module": "filetest_twice"}}}}"#
    ));
    let recs = once(&s, None).unwrap().recs();
    assert_eq!(recs.len(), 2);
    assert!(recs[0].key.get("n").is_none(), "{:?}", recs[0].key);
    assert_eq!(recs[1].key.get("n"), Some(&Value::Int(1)));
    assert_ne!(recs[0].key, recs[1].key);
}

/// fit's `TestBadCheckpoint`: a checkpoint whose file has a bad fingerprint, or a negative
/// offset, fails the run; one naming a file twice keeps the first.
#[test]
fn bad_checkpoint() {
    let dir = TempDir::new();
    let path = dir.join("a.log");
    append(&path, "one\ntwo\n");
    let s = source(&paths(&[&path]));
    for from in [
        r#"{"files": [{"dev": 1, "ino": 2, "fp": "zz", "path": "x", "off": 0}]}"#,
        r#"{"files": [{"dev": 1, "ino": 2, "fp": "1f", "path": "x", "off": -1}]}"#,
    ] {
        let err = once(&s, Some(from.into())).err().unwrap();
        assert!(err.contains("a bad fingerprint or offset"), "{from}: {err}");
    }
    let c = once(&s, None).unwrap();
    assert_eq!(c.lines().len(), 2);
    let last = c.last().unwrap();
    let file = last
        .strip_prefix("{\"files\":[")
        .and_then(|r| r.strip_suffix("]}"))
        .unwrap();
    let dup = file.replace("\"off\":8", "\"off\":0");
    append(&path, "three\n");
    let from = format!("{{\"files\":[{file},{dup}]}}");
    assert_eq!(once(&s, Some(from)).unwrap().lines(), ["three"]);
}

// ---- tail_test.go

/// Writes numbered lines to `dir/app.log`, rotating it now and then by rename and by copy and
/// truncation, and deleting rotated files once every line they hold was delivered.
struct Writer {
    dir: PathBuf,
    f: Option<fs::File>,
    n: usize,
    in_file: usize,
    rotated: Vec<(PathBuf, usize)>,
    ops: usize,
}

impl Writer {
    fn path(&self) -> PathBuf {
        self.dir.join("app.log")
    }

    fn open(&mut self) {
        self.f = Some(
            OpenOptions::new()
                .append(true)
                .create(true)
                .open(self.path())
                .unwrap(),
        );
    }

    fn line(&mut self) {
        let l = format!("line {:06}\n", self.n);
        self.f.as_mut().unwrap().write_all(l.as_bytes()).unwrap();
        self.n += 1;
        self.in_file += 1;
    }

    /// Rotates as logrotate's default does.
    fn rename(&mut self) {
        self.f = None;
        self.ops += 1;
        let to = self.dir.join(format!("app.log.r{}", self.ops));
        fs::rename(self.path(), &to).unwrap();
        self.rotated.push((to, self.n - 1));
        self.open();
        self.in_file = 0;
    }

    /// Rotates as logrotate's copytruncate does; the copy is made under another name and
    /// renamed into place, so that it is whole when found.
    fn copy_truncate(&mut self) {
        self.ops += 1;
        let (tmp, to) = (
            self.dir.join("copy.tmp"),
            self.dir.join(format!("app.log.c{}", self.ops)),
        );
        fs::copy(self.path(), &tmp).unwrap();
        fs::rename(&tmp, &to).unwrap();
        self.f.as_ref().unwrap().set_len(0).unwrap();
        self.rotated.push((to, self.n - 1));
        self.in_file = 0;
    }

    /// Deletes the oldest rotated file, once every line up to its last was delivered.
    fn delete_delivered(&mut self, delivered: &dyn Fn(usize) -> bool) {
        if let Some((p, last)) = self.rotated.first() {
            if delivered(*last) {
                fs::remove_file(p).unwrap();
                self.rotated.remove(0);
            }
        }
    }
}

/// What the memory store holds, deduplicated by key.
#[derive(Default)]
struct Delivery {
    by_key: HashMap<String, usize>,
    lines: HashMap<usize, Vec<String>>,
    up_to: usize,
    stored: usize,
}

fn rec_key(r: &Record) -> (String, i64) {
    let file = String::from_utf8_lossy(&text_of(key_part(r, "file"))).into_owned();
    (file, key_part(r, "offset").as_int())
}

impl Delivery {
    fn update(&mut self, recs: &[Arc<Record>]) {
        for r in recs.iter().skip(self.stored) {
            let l = line_of(r);
            let n: usize = l
                .strip_prefix("line ")
                .and_then(|n| n.parse().ok())
                .unwrap_or_else(|| panic!("a bad line {l:?}"));
            let (file, off) = rec_key(r);
            let key = format!("{file}@{off}");
            if let Some(old) = self.by_key.get(&key) {
                assert_eq!(*old, n, "key {key} holds line {old} and line {n}");
                continue;
            }
            self.by_key.insert(key.clone(), n);
            self.lines.entry(n).or_default().push(key);
        }
        self.stored = recs.len();
        while self.lines.contains_key(&self.up_to) {
            self.up_to += 1;
        }
    }
}

/// A seed for the test's choices, logged, from the time.
fn seed() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos() as u64
}

/// A small PRNG (xorshift), so that a run is repeated by its seed.
struct Rnd(u64);

impl Rnd {
    fn n(&mut self, below: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % below as u64) as usize
    }
}

/// fit's `TestTailAcrossRotationsAndCrashes`: numbered lines written while the file is rotated
/// by rename and by copy and truncation and rotated files deleted, the pipeline killed at
/// random points: every line is delivered, and no line under two keys, so that a sink writing by
/// key holds each line once.
#[test]
fn tail_across_rotations_and_crashes() {
    let seed = seed() | 1;
    eprintln!("seed {seed}");
    let mut rnd = Rnd(seed);
    let dir = TempDir::new();
    let (log_dir, state_dir) = (dir.0.join("logs"), dir.join("state"));
    fs::create_dir(&log_dir).unwrap();
    let store = format!("tail-{seed}");
    let mem = memory_store(&store);
    let pipeline = format!(
        r#"{{"name": "tail", "checkpoint_interval": "1ms",
        "source": {{"module": "file", "params": {{"paths": [{:?}], "scan_interval": "15ms", "poll_interval": "2ms",
            "close_after": "3s", "fingerprint_bytes": 64}}}},
        "queue": {{"max_records": {}}},
        "sinks": [{{"name": "m", "sink": {{"module": "memory", "params": {{"store": {store:?}, "max_records": 1000000}}}},
            "batch": {{"max_records": {}, "max_wait": "1ms"}}}}]}}"#,
        log_dir.join("app.log*").to_string_lossy(),
        20 + rnd.n(200),
        1 + rnd.n(50)
    );
    let cfg = sync_config(&state_dir, &pipeline).unwrap();
    let d = Arc::new(Mutex::new(Delivery::default()));
    let delivered = {
        let (d, mem) = (Arc::clone(&d), Arc::clone(&mem));
        move |n: usize| {
            let mut d = d.lock().unwrap();
            d.update(&mem.records());
            d.up_to > n
        }
    };

    const TOTAL: usize = 4000;
    let wrote = Arc::new(AtomicUsize::new(0));
    let writer = {
        let (wrote, log_dir, delivered) = (Arc::clone(&wrote), log_dir.clone(), delivered.clone());
        let mut wrnd = Rnd(seed.rotate_left(17) | 1);
        thread::spawn(move || {
            let mut w = Writer {
                dir: log_dir,
                f: None,
                n: 0,
                in_file: 0,
                rotated: Vec::new(),
                ops: 0,
            };
            w.open();
            while w.n < TOTAL {
                w.line();
                wrote.store(w.n, Ordering::SeqCst);
                if w.in_file >= 20 && wrnd.n(60) == 0 {
                    if wrnd.n(2) == 0 {
                        w.rename();
                    } else {
                        w.copy_truncate();
                    }
                }
                if w.n % 100 == 0 {
                    w.delete_delivered(&delivered);
                }
                if w.n % 25 == 0 {
                    // The writer's pace: a log written over time, not at once.
                    thread::sleep(Duration::from_millis(1));
                }
            }
            w.ops
        })
    };

    let options = |crash: Option<akit_sync::CrashHook>| Options {
        registry: registry(),
        crash,
        log: Some(Arc::new(|_, _| {})),
        ..Options::default()
    };
    // The records a run wrote past the checkpoint it saved, killed or stopped, which the next
    // run may read again, from a copy under another key, too.
    let mut replayable: HashSet<String> = HashSet::new();
    let mut kills = 0;
    let mut round = 0;
    while wrote.load(Ordering::SeqCst) < TOTAL || round < 4 {
        round += 1;
        let at = Point::ALL[rnd.n(Point::ALL.len())];
        let nth = 1 + rnd.n(300) as u32;
        let seen = Arc::new(AtomicU32::new(0));
        let rt = Runtime::new(options(Some(Arc::new(move |_: &str, p: Point| {
            p == at && seen.fetch_add(1, Ordering::SeqCst) + 1 == nth
        }))));
        rt.apply(Some(&cfg)).unwrap();
        let from = mem.len();
        let run_for = Duration::from_millis(50 + rnd.n(200) as u64);
        let killed = rt.wait(run_for, |all| all.iter().any(|s| s.state == "killed"));
        rt.close(T);
        if killed {
            kills += 1;
        }
        uncovered(&state_dir, &mem.records()[from..], &mut replayable);
    }
    let ops = writer.join().unwrap();
    let rt = Runtime::new(options(None));
    rt.apply(Some(&cfg)).unwrap();
    let until = Instant::now() + T;
    while !delivered(TOTAL - 1) {
        assert!(
            Instant::now() < until,
            "lines up to {} delivered of {TOTAL} ({ops} rotations)",
            d.lock().unwrap().up_to
        );
        let _ = mem.wait_len(mem.len() + 1, Duration::from_millis(20));
    }
    rt.close(T);
    let mut d = d.lock().unwrap();
    d.update(&mem.records());
    for n in 0..TOTAL {
        let keys = d.lines.get(&n).cloned().unwrap_or_default();
        let covered = keys.iter().filter(|k| !replayable.contains(*k)).count();
        assert!(
            !keys.is_empty() && covered <= 1 && !(keys.len() > 1 && covered == keys.len()),
            "line {n} delivered under {} keys, {covered} of them saved by a checkpoint: {keys:?}",
            keys.len()
        );
    }
    eprintln!(
        "{} records stored, {TOTAL} lines, {ops} rotations, {kills} kills, {} records past a run's checkpoint",
        mem.len(),
        replayable.len()
    );
    mem.reset();
}

/// Adds to `replayable` the keys of `recs` the checkpoint saved in `state` does not cover.
fn uncovered(state: &str, recs: &[Arc<Record>], replayable: &mut HashSet<String>) {
    let path = Path::new(state).join("tail.json");
    let files = if path.exists() {
        read_checkpoint(&path)
            .unwrap()
            .position
            .map(|p| files_in(&p))
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    for r in recs {
        let (key, off) = rec_key(r);
        if !files.iter().any(|(k, o)| *k == key && *o > off) {
            replayable.insert(format!("{key}@{off}"));
        }
    }
}

// ---- sink_test.go

fn records(n: usize) -> Vec<Arc<Record>> {
    (0..n)
        .map(|i| {
            let mut r = Record::default();
            r.namespace = "ns".into();
            r.op = Some(Op::Insert);
            r.key = Value::Int(i as i64);
            r.after = Value::Map(vec![
                Field::new("line", Value::String(format!("record {i:04}"))),
                Field::new("n", Value::Int(i as i64)),
            ]);
            Arc::new(r)
        })
        .collect()
}

fn sink_conf(params: &str) -> Result<akit_config::sync::FileSink, String> {
    let s = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}}, "sinks": [{{"name": "s", "sink": {{"module": "file", "params": {params}}}}}]}}]}}}}"#
        ),
        None,
    )
    .map_err(|e| e.to_string())?
    .sync
    .unwrap();
    match &s.pipelines[0].sinks[0].sink {
        SinkModule::File(f) => Ok(f.clone()),
        other => panic!("{other:?}"),
    }
}

fn sink(files: &Files, params: &str) -> FileSink {
    FileSink::with_files(&sink_conf(params).unwrap(), &registry(), files.clone()).unwrap()
}

/// A rotated file's order: its time, then the number a name taken already got.
fn rotated_order(name: &str) -> (String, u32) {
    let tail = name.rsplit('.').next().unwrap_or_default();
    match tail.split_once('-') {
        Some((ms, n)) => (
            name[..name.len() - tail.len()].to_owned() + ms,
            n.parse().unwrap_or(0),
        ),
        None => (name.to_owned(), 0),
    }
}

/// fit's `TestSinkRotates`: lines written through the log file sink, rotated by size as a log
/// is.
#[test]
fn sink_rotates() {
    let dir = TempDir::new();
    let files = Files::new();
    let path = dir.join("out.log");
    let s = sink(
        &files,
        &format!(r#"{{"path": {path:?}, "rotate": {{"max_bytes": 1000, "compress": false}}}}"#),
    );
    let recs = records(300);
    for chunk in recs.chunks(50) {
        s.write(&Ctx::new(), chunk).unwrap();
    }
    let mut names: Vec<String> = fs::read_dir(&dir.0)
        .unwrap()
        .map(|e| e.unwrap().path().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(&format!("{path}.")))
        .collect();
    assert!(names.len() >= 3, "rotated into {names:?}");
    names.sort_by_key(|n| rotated_order(n));
    names.push(path.clone());
    let mut all = String::new();
    for n in &names {
        let data = fs::read_to_string(n).unwrap();
        assert!(data.len() <= 1000, "{n} holds {} bytes", data.len());
        all.push_str(&data);
    }
    let lines: Vec<&str> = all.trim_end_matches('\n').split('\n').collect();
    assert_eq!(lines.len(), 300);
    for (i, l) in lines.iter().enumerate() {
        assert_eq!(*l, format!("record {i:04}"), "line {i}");
    }
    // The file is the logs' own: listed with them.
    assert!(files.get(&path).is_some(), "the logs do not list the file");
    // One sink per path, and none on a log's file.
    let other = sink(&files, &format!(r#"{{"path": {path:?}}}"#));
    let err = other.write(&Ctx::new(), &recs[..1]).unwrap_err();
    assert!(err.error.contains("another sync file sink"), "{err}");
    let log_path = dir.join("akit.log");
    let lf = files
        .open(&log_path, None, akit_observe::Zone::utc())
        .unwrap();
    let err = sink(&files, &format!(r#"{{"path": {log_path:?}}}"#))
        .write(&Ctx::new(), &recs[..1])
        .unwrap_err();
    assert!(err.error.contains("akit's log"), "{err}");
    drop(lf);
    drop(other);
    drop(s);
    assert!(files.get(&path).is_none(), "the file is still open");
}

/// fit's `TestSinkFormats`.
#[test]
fn sink_formats() {
    let dir = TempDir::new();
    let files = Files::new();
    let mut recs = records(2);
    let r = Arc::make_mut(&mut recs[1]);
    r.after = Value::Null;
    r.before = Value::Map(vec![Field::new("n", Value::Int(9))]);
    r.op = Some(Op::Delete);
    r.commit_time = Some(Time::utc(1_794_099_723, 0)); // 2026-11-08T01:02:03Z
    for (i, (params, want)) in [
        (
            r#""codec": {"module": "json"}"#,
            "{\"line\":\"record 0000\",\"n\":0}\n{\"n\":9}\n",
        ),
        (
            r#""codec": {"module": "csv", "params": {"columns": ["n", "line"]}}"#,
            "0,record 0000\n9,\n",
        ),
        (
            r#""template": "{$op} {$namespace} {n} {{x} {$key} [{$commit_time}]""#,
            "insert ns 0 {x} 0 []\ndelete ns 9 {x} 1 [2026-11-08T01:02:03Z]\n",
        ),
        (r#""codec": {"module": "line"}"#, "record 0000\n{\"namespace\":\"ns\",\"op\":\"delete\",\"key\":{\"int\":1},\"before\":{\"map\":{\"n\":{\"int\":9}}},\"commit_time\":\"2026-11-08T01:02:03Z\"}\n"),
    ]
    .into_iter()
    .enumerate()
    {
        let path = dir.join(&format!("f{i}.log"));
        let s = sink(&files, &format!(r#"{{"path": {path:?}, {params}}}"#));
        s.write(&Ctx::new(), &recs).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), want, "{params}");
    }
    for params in [
        r#"{"path": ""}"#,
        r#"{"path": "x", "template": "{"}"#,
        r#"{"path": "x", "template": "{$nope}"}"#,
        r#"{"path": "x", "template": "{a}", "codec": {"module": "line"}}"#,
        r#"{"path": "x", "rotate": {"interval": "10ms"}}"#,
    ] {
        assert!(sink_conf(params).is_err(), "{params} loaded");
    }
    for params in [
        r#"{"path": "x", "time_zone": "Nowhere/Else"}"#,
        r#"{"path": "x", "codec": {"module": "nope"}}"#,
    ] {
        let c = sink_conf(params).unwrap();
        assert!(
            FileSink::with_files(&c, &registry(), files.clone()).is_err(),
            "{params} loaded"
        );
    }
    // A record the codec cannot encode fails, those before it written.
    let path = dir.join("bad.log");
    let s = sink(
        &files,
        &format!(r#"{{"path": {path:?}, "codec": {{"module": "json"}}}}"#),
    );
    let mut bad = records(3);
    Arc::make_mut(&mut bad[1]).after =
        Value::Map(vec![Field::new("j", Value::Json("{nope".into()))]);
    let err: WriteError = s.write(&Ctx::new(), &bad).unwrap_err();
    assert_eq!(err.index, Some(1));
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "{\"line\":\"record 0000\",\"n\":0}\n"
    );
}

/// fit's `TestFileToFile`: records copied through a pipeline from a file sink back into a file
/// source, in the record form of the json codec.
#[test]
fn file_to_file() {
    let dir = TempDir::new();
    let out = dir.join("out.ndjson");
    let state = dir.join("state");
    let store = format!("file-to-file-{}", seed());
    let mem = memory_store(&store);
    let pipeline = |name: &str, source: &str, sink: &str| {
        format!(
            r#"{{"name": {name:?}, "mode": "once", "source": {source}, "sinks": [{{"name": "s", "sink": {sink}, "batch": {{"max_wait": "1ms"}}}}]}}"#
        )
    };
    let run = |cfg: akit_config::sync::Sync, name: &str| {
        let rt = Runtime::new(Options {
            registry: registry(),
            log: Some(Arc::new(|_, _| {})),
            ..Options::default()
        });
        rt.apply(Some(&cfg)).unwrap();
        assert!(
            rt.wait(T, |all| all.iter().any(|s| s.state == "finished")),
            "{name}: {:?}",
            rt.pipeline(name)
        );
        rt.close(T);
    };
    let record = r#"{"module": "json", "params": {"form": "record"}}"#;
    run(
        sync_config(
            &state,
            &pipeline(
                "write",
                r#"{"module": "generate", "params": {"records": 50}}"#,
                &format!(
                    r#"{{"module": "file", "params": {{"path": {out:?}, "codec": {record}}}}}"#
                ),
            ),
        )
        .unwrap(),
        "write",
    );
    run(
        sync_config(
            &state,
            &pipeline(
                "read",
                &format!(
                    r#"{{"module": "file", "params": {{"paths": [{out:?}], "codec": {record}}}}}"#
                ),
                &format!(r#"{{"module": "memory", "params": {{"store": {store:?}}}}}"#),
            ),
        )
        .unwrap(),
        "read",
    );
    let recs = mem.records();
    assert_eq!(recs.len(), 50);
    for (i, r) in recs.iter().enumerate() {
        let want = generate_record("", i as u64, 50, 1);
        assert_eq!(r.op, want.op, "record {i}");
        assert_eq!(r.key, want.key, "record {i}");
        assert_eq!(r.after, want.after, "record {i}");
        assert_eq!(r.before, want.before, "record {i}");
        assert_eq!(r.namespace, out, "record {i}");
    }
    mem.reset();
}

/// The sink's file is the process's log files' (fit's `logs.DefaultFiles`): a sink made by the
/// registry, as `akit run` makes it, writes through [`Files::process`].
#[test]
fn sink_writes_through_the_process_files() {
    let dir = TempDir::new();
    let path = dir.join("p.log");
    let c = sink_conf(&format!(r#"{{"path": {path:?}}}"#)).unwrap();
    let s = FileSink::new(&c, &registry()).unwrap();
    s.write(&Ctx::new(), &records(1)).unwrap();
    assert!(Files::process().get(&path).is_some());
    drop(s);
    assert!(Files::process().get(&path).is_none());
    assert_eq!(fs::read_to_string(&path).unwrap(), "record 0000\n");
}

/// A source stops when its pipeline does, at once, its files closed.
#[test]
fn stops_when_told() {
    let dir = TempDir::new();
    let path = dir.join("a.log");
    append(&path, "a\n");
    let clock = FakeClock::new();
    let s = Arc::new(on(
        &clock,
        &format!(r#"{{"paths": [{path:?}], "poll_interval": "1h"}}"#),
    ));
    let (c, stop) = stream(Arc::clone(&s), None);
    c.wait_lines(1, &clock, Duration::ZERO);
    assert_eq!(stop.stop().unwrap_err(), "context canceled");
    assert_eq!(s.open_files(), 0);
}

/// fit's `conntest_test.go` (I195b): the source's test lists the globs' roots and opens their
/// files; the sink's opens its file or makes one beside it, and refuses a path another sink or a
/// directory holds.
#[test]
fn connection_tests() {
    let d = TempDir::new();
    let ctx = Ctx::new();
    // The source: a root that is not there fails; a glob matching nothing passes.
    let s = source(&format!(r#"{{"paths": [{:?}]}}"#, d.join("none/*.log")));
    assert!(s.test(&ctx).unwrap_err().contains("none"));
    let s = source(&format!(r#"{{"paths": [{:?}]}}"#, d.join("*.log")));
    s.test(&ctx).unwrap();
    append(&d.join("a.log"), "x\n");
    s.test(&ctx).unwrap();
    fs::create_dir_all(d.join("dir.log")).unwrap();
    s.test(&ctx).unwrap();
    assert!(s.connection_test(&ctx).unwrap().is_ok());

    // The sink: none there, a file is made and removed beside it; one there opens.
    let files = Files::default();
    let k = sink(&files, &format!(r#"{{"path": {:?}}}"#, d.join("out.log")));
    k.test(&ctx).unwrap();
    assert!(!fs::exists(d.join("out.log")).unwrap());
    let left: Vec<_> = fs::read_dir(&d.0)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert!(
        !left
            .iter()
            .any(|n| n.to_string_lossy().contains("akit-test")),
        "{left:?}"
    );
    append(&d.join("out.log"), "");
    k.test(&ctx).unwrap();
    // A directory in its place, or a directory that is not there, fails.
    let k = sink(&files, &format!(r#"{{"path": {:?}}}"#, d.join("dir.log")));
    assert!(k.test(&ctx).unwrap_err().contains("not a regular file"));
    let k = sink(
        &files,
        &format!(r#"{{"path": {:?}}}"#, d.join("none/out.log")),
    );
    assert!(k.test(&ctx).unwrap_err().contains("takes no new file"));
    // Another sink writing the path fails it.
    let a = sink(&files, &format!(r#"{{"path": {:?}}}"#, d.join("w.log")));
    let b = sink(&files, &format!(r#"{{"path": {:?}}}"#, d.join("w.log")));
    a.write(&ctx, &[Arc::new(Record::default())]).unwrap();
    a.test(&ctx).unwrap();
    assert!(b.test(&ctx).unwrap_err().contains("another sync file sink"));
    assert!(b.connection_test(&ctx).unwrap().is_err());
}
