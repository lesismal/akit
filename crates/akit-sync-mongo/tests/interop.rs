//! fit's MongoDB interop tests (`test/sync/mongo_test.go`, `mongo_source_test.go` and
//! `mongo_sink_test.go`), ported: the client, the source and the sink against real replica sets,
//! one of each version from 6 to 8, started by `tests/mongo.sh` on the benchmark host.
//!
//! The sets are named by `AKIT_SYNC_MONGO_6`, `_7` and `_8` (connection strings, the password
//! URL-escaped), their TLS's CA by `AKIT_SYNC_MONGO_CA`. The source's and the sink's tests need
//! the password once more, unescaped, in `AKIT_SYNC_MONGO_PASSWORD`: the connectors refuse a
//! password in `uri` and read it from the variable `password_env` names, and a test cannot set
//! one (`set_var` is unsafe). Without the variables each test passes at once, saying why; with
//! `AKIT_SYNC_INTEROP=required` it fails instead.
//!
//! Each test runs the versions in turn, within a hang guard, on databases of its own
//! (`akit_<test>_<pid>_<set>`) dropped at its end.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

#[path = "interop/sink.rs"]
mod sink;
#[path = "interop/source.rs"]
mod source;
#[path = "interop/wire.rs"]
mod wire;

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use akit_config::sync::MongoConn;
use akit_sync::{Ctx, Record, Registry};
use akit_sync_mongo::doc;
use akit_sync_mongo::wire::{Client, Cursor, CursorOptions, D, Options, Raw, Sequence, parse_uri};
use akit_sync_net::Net;

/// The variable the source's and the sink's `password_env` name.
pub(crate) const PASSWORD_ENV: &str = "AKIT_SYNC_MONGO_PASSWORD";

/// A replica set under test: `mongo6`, and its connection string.
#[derive(Debug, Clone)]
pub(crate) struct Set {
    pub(crate) name: String,
    pub(crate) uri: String,
}

fn required() -> bool {
    std::env::var("AKIT_SYNC_INTEROP").is_ok_and(|v| v == "required")
}

/// Passes the test, saying why, or fails it when the interop tests are required.
pub(crate) fn skip(test: &str, why: &str) {
    assert!(!required(), "{test}: {why}");
    eprintln!("{test}: skipped: {why}");
}

/// The tests run one at a time, as fit's do: a step down of one would fail the others' writes.
static SERIAL: Mutex<()> = Mutex::new(());

/// Holds [`SERIAL`] while the test runs, through its sets.
pub(crate) struct Serial(#[allow(dead_code)] MutexGuard<'static, ()>);

/// The sets of `AKIT_SYNC_MONGO_6`, `_7` and `_8`, in that order, and the lock the test holds
/// while it runs them; none, and the test is skipped.
pub(crate) fn sets(test: &str) -> (Serial, Vec<Set>) {
    let lock = Serial(SERIAL.lock().unwrap_or_else(PoisonError::into_inner));
    let sets: Vec<Set> = ["6", "7", "8"]
        .iter()
        .filter_map(|v| {
            let uri = std::env::var(format!("AKIT_SYNC_MONGO_{v}")).ok()?;
            (!uri.is_empty()).then(|| Set {
                name: format!("mongo{v}"),
                uri,
            })
        })
        .collect();
    if sets.is_empty() {
        skip(
            test,
            "no MongoDB: AKIT_SYNC_MONGO_6, _7 and _8 are not set (crates/akit-sync-mongo/tests/mongo.sh prints them)",
        );
    }
    (lock, sets)
}

/// The sets, for a test of the source or the sink: none, and the test is skipped, when the
/// password is not in [`PASSWORD_ENV`] too; one there that is not the sets' fails it.
pub(crate) fn conn_sets(test: &str) -> (Serial, Vec<Set>) {
    let (lock, sets) = sets(test);
    if sets.is_empty() {
        return (lock, sets);
    }
    let Some(pw) = std::env::var(PASSWORD_ENV).ok().filter(|p| !p.is_empty()) else {
        skip(
            test,
            "AKIT_SYNC_MONGO_PASSWORD is not set (the sets' password, unescaped: the connectors read it from password_env)",
        );
        return (lock, Vec::new());
    };
    for s in &sets {
        let o = parse_uri(&s.uri).unwrap();
        assert_eq!(
            o.password, pw,
            "{test}: AKIT_SYNC_MONGO_PASSWORD is not the password of {}'s connection string",
            s.name
        );
    }
    (lock, sets)
}

/// The CA file of the sets' TLS, when `AKIT_SYNC_MONGO_CA` names one.
pub(crate) fn ca() -> Option<String> {
    std::env::var("AKIT_SYNC_MONGO_CA")
        .ok()
        .filter(|c| !c.is_empty())
}

/// A context cancelled after `d`: a hang guard. It stops every call made with it, or with a
/// child of it.
pub(crate) fn guard(d: Duration) -> Ctx {
    let ctx = Ctx::new();
    let c = ctx.clone();
    std::thread::spawn(move || {
        if !c.wait(d) {
            eprintln!("the hang guard of {d:?} cancels the test's calls");
            c.cancel();
        }
    });
    ctx
}

/// A database of the test's own on the set: `akit_<test>_<pid>_<set>`.
pub(crate) fn db_name(test: &str, set: &Set) -> String {
    format!("akit_{test}_{}_{}", std::process::id(), set.name)
}

/// A client of the connection string `uri`, its options changed by `edit`.
pub(crate) fn client(uri: &str, edit: impl FnOnce(&mut Options)) -> Client {
    let mut o = parse_uri(uri).unwrap();
    edit(&mut o);
    Client::new(Net::own().unwrap(), o).unwrap()
}

/// The registry of the pipelines: the standard modules and `mongo`'s.
pub(crate) fn registry() -> Registry {
    akit_sync_mongo::register(Registry::standard())
}

/// The name of a command: its first key.
fn cmd_name(cmd: &D) -> &str {
    cmd.0.first().map_or("", |e| e.key.as_str())
}

/// Runs `cmd` on `db`, failing the test on an error.
pub(crate) fn run(c: &Client, ctx: &Ctx, db: &str, cmd: &D) -> Vec<u8> {
    run_seqs(c, ctx, db, cmd, &[])
}

/// Runs `cmd` on `db` with the document sequences `seqs`, failing the test on an error.
pub(crate) fn run_seqs(c: &Client, ctx: &Ctx, db: &str, cmd: &D, seqs: &[Sequence<'_>]) -> Vec<u8> {
    c.run(ctx, None, db, cmd, seqs)
        .unwrap_or_else(|e| panic!("{}: {e}", cmd_name(cmd)))
}

/// The int `k` of the answer `r`.
pub(crate) fn int_of(r: &[u8], k: &str) -> i64 {
    Raw(r)
        .lookup(k)
        .and_then(|v| v.int())
        .unwrap_or_else(|| panic!("no int {k} in {}", Raw(r)))
}

/// Inserts `docs` into `db.coll`, with write concern `majority`.
pub(crate) fn insert(c: &Client, ctx: &Ctx, db: &str, coll: &str, docs: Vec<D>) {
    run(
        c,
        ctx,
        db,
        &doc! {"insert" => coll, "documents" => docs, "writeConcern" => doc!{"w" => "majority"}},
    );
}

/// Drops the database `db`.
pub(crate) fn drop_db(c: &Client, ctx: &Ctx, db: &str) {
    run(c, ctx, db, &doc! {"dropDatabase" => 1i32});
}

/// The documents of the cursor, each copied out.
pub(crate) fn drain(ctx: &Ctx, mut cur: Cursor) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    while let Some(d) = cur.next(ctx, None).unwrap() {
        out.push(d.0.to_vec());
    }
    out
}

/// A collection's documents, sorted by `_id`.
pub(crate) fn docs_raw(c: &Client, ctx: &Ctx, db: &str, coll: &str) -> Vec<Vec<u8>> {
    let cur = c
        .cursor(
            ctx,
            None,
            db,
            &doc! {"find" => coll, "sort" => doc!{"_id" => 1i32}},
            CursorOptions::default(),
        )
        .unwrap();
    drain(ctx, cur)
}

/// A collection's documents, sorted by `_id`, as plain JSON.
pub(crate) fn docs_text(c: &Client, ctx: &Ctx, db: &str, coll: &str) -> Vec<String> {
    docs_raw(c, ctx, db, coll)
        .iter()
        .map(|d| Raw(d).to_string())
        .collect()
}

/// The connection params of the connectors for `set`: the password left out of the connection
/// string, read from [`PASSWORD_ENV`]; the user in the string, or in `username` when
/// `user_apart`; TLS with the CA when `tls` and the CA is known.
pub(crate) fn conn(set: &Set, user_apart: bool, tls: bool) -> MongoConn {
    let (scheme, rest) = set.uri.split_once("://").unwrap();
    let at = rest.rfind('@').expect("a connection string with a user");
    let user = rest[..at].split_once(':').map_or(&rest[..at], |(u, _)| u);
    let hosts = &rest[at + 1..];
    let mut c = MongoConn {
        password_env: PASSWORD_ENV.to_owned(),
        ..MongoConn::default()
    };
    if user_apart {
        c.uri = format!("{scheme}://{hosts}");
        user.clone_into(&mut c.username);
    } else {
        c.uri = format!("{scheme}://{user}@{hosts}");
    }
    if tls && let Some(ca) = ca() {
        c.tls = true;
        c.ca_file = ca;
    }
    c
}

/// `c` as a pipeline's JSON params (without the closing brace), to add fields to.
pub(crate) fn conn_json(c: &MongoConn) -> String {
    let mut s = format!(
        "{{\"uri\": {:?}, \"password_env\": {:?}",
        c.uri, c.password_env
    );
    if !c.username.is_empty() {
        s.push_str(&format!(", \"username\": {:?}", c.username));
    }
    if c.tls {
        s.push_str(&format!(", \"tls\": true, \"ca_file\": {:?}", c.ca_file));
    }
    s
}

/// The record's `_id` as plain JSON: `3`, `"s1"`.
pub(crate) fn rec_id(r: &Record) -> String {
    let id = r.key.get("_id").cloned().unwrap_or_default();
    let mut b = String::new();
    akit_sync::append_plain(&mut b, &id).unwrap();
    b
}

/// A directory of the test's own, removed when dropped.
#[derive(Debug)]
pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub(crate) fn new(name: &str) -> TempDir {
        let d = std::env::temp_dir().join(format!(
            "akit-sync-mongo-interop-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        TempDir(d)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A sync config of the JSON pipeline `p`, its state in `dir`.
pub(crate) fn sync_config(dir: &Path, p: &str) -> akit_config::sync::Sync {
    let src = format!(
        r#"{{"sync": {{"state_dir": {:?}, "pipelines": [{p}]}}}}"#,
        dir.to_string_lossy()
    );
    akit_config::from_json(&src, None)
        .unwrap_or_else(|e| panic!("{e:?}\n{src}"))
        .sync
        .unwrap()
}

/// SplitMix64: the tests' random numbers, from a seed they print.
#[derive(Debug)]
pub(crate) struct Rand(u64);

impl Rand {
    pub(crate) fn new(seed: u64) -> Rand {
        Rand(seed)
    }

    pub(crate) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number below `n`.
    pub(crate) fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

/// A seed of the time.
pub(crate) fn seed() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos() as u64
        ^ u64::from(std::process::id())
}
