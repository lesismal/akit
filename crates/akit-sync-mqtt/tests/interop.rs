//! fit's MQTT interop tests (`test/sync/mqtt_test.go` and `mqtt_session_test.go`), ported: the
//! client, the source and the sink against Mosquitto 2 and EMQX 5, in versions 3.1.1 and 5,
//! started by `tests/mqtt.sh` on the benchmark host.
//!
//! The brokers are named by `AKIT_SYNC_MQTT_MOSQUITTO` and `AKIT_SYNC_MQTT_EMQX` (each test runs
//! on those set), Mosquitto's password and TLS listeners by `AKIT_SYNC_MQTT_MOSQUITTO_AUTH` and
//! `_TLS` with `AKIT_SYNC_MQTT_CA`, `AKIT_SYNC_MQTT_USER` and `AKIT_SYNC_MQTT_PASSWORD` (which the
//! connectors read through `password_env`: a test cannot set a variable, `set_var` being
//! unsafe), `AKIT_SYNC_MQTT_WRONG_PASSWORD` a password they refuse, and EMQX's SCRAM node by
//! `AKIT_SYNC_MQTT_EMQX_SCRAM`. Without the variables each test passes at once, saying why; with
//! `AKIT_SYNC_INTEROP=required` it fails instead.
//!
//! The tests run one at a time, within hang guards, each on client IDs and topics of its own.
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

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use akit_sync::{CrashHook, Ctx, Options, Registry, Runtime, Value};
use akit_sync_mqtt::wire::{Client, Config, Message, VERSION_5, VERSION_311};
use akit_sync_net::Net;

/// The variable the connectors' `password_env` names: the brokers' password.
pub(crate) const PASSWORD_ENV: &str = "AKIT_SYNC_MQTT_PASSWORD";
/// A variable holding a password the brokers refuse.
pub(crate) const WRONG_ENV: &str = "AKIT_SYNC_MQTT_WRONG_PASSWORD";

/// The versions each test runs in.
pub(crate) const VERSIONS: [&str; 2] = ["3.1.1", "5"];

/// A broker under test: `mosquitto`, and its address.
#[derive(Debug, Clone)]
pub(crate) struct Broker {
    pub(crate) name: &'static str,
    pub(crate) addr: String,
}

fn required() -> bool {
    std::env::var("AKIT_SYNC_INTEROP").is_ok_and(|v| v == "required")
}

/// Passes the test, saying why, or fails it when the interop tests are required.
pub(crate) fn skip(test: &str, why: &str) {
    assert!(!required(), "{test}: {why}");
    eprintln!("{test}: skipped: {why}");
}

/// The tests run one at a time, as fit's do.
static SERIAL: Mutex<()> = Mutex::new(());

/// Holds [`SERIAL`] while the test runs.
pub(crate) struct Serial(#[allow(dead_code)] MutexGuard<'static, ()>);

pub(crate) fn serial() -> Serial {
    Serial(SERIAL.lock().unwrap_or_else(PoisonError::into_inner))
}

/// The variable `name`, or `None` with the test skipped (`tests/mqtt.sh` prints it).
pub(crate) fn env(test: &str, name: &str) -> Option<String> {
    let v = std::env::var(name).ok().filter(|v| !v.is_empty());
    if v.is_none() {
        skip(
            test,
            &format!("{name} is not set (crates/akit-sync-mqtt/tests/mqtt.sh prints it)"),
        );
    }
    v
}

/// The brokers of `AKIT_SYNC_MQTT_MOSQUITTO` and `AKIT_SYNC_MQTT_EMQX`, and the lock the test
/// holds while it runs; none, and the test is skipped.
pub(crate) fn brokers(test: &str) -> (Serial, Vec<Broker>) {
    let lock = serial();
    let bs: Vec<Broker> = [
        ("mosquitto", "AKIT_SYNC_MQTT_MOSQUITTO"),
        ("emqx", "AKIT_SYNC_MQTT_EMQX"),
    ]
    .iter()
    .filter_map(|(name, var)| {
        let addr = std::env::var(var).ok().filter(|a| !a.is_empty())?;
        Some(Broker { name, addr })
    })
    .collect();
    if bs.is_empty() {
        skip(
            test,
            "no MQTT broker: AKIT_SYNC_MQTT_MOSQUITTO and AKIT_SYNC_MQTT_EMQX are not set \
             (crates/akit-sync-mqtt/tests/mqtt.sh prints them)",
        );
    }
    (lock, bs)
}

/// Runs `f` on every broker in both versions.
pub(crate) fn each(test: &str, mut f: impl FnMut(&Broker, &str)) {
    let (_serial, bs) = brokers(test);
    for b in &bs {
        for v in VERSIONS {
            eprintln!("{test}: {} {v}", b.name);
            f(b, v);
        }
    }
}

pub(crate) fn version(v: &str) -> u8 {
    if v == "3.1.1" { VERSION_311 } else { VERSION_5 }
}

/// A name of the test's own, for topics and client IDs.
pub(crate) fn name(test: &str, b: &Broker, v: &str) -> String {
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos()
        % 1_000_000_000;
    format!(
        "akit-{test}-{}-{}-{}-{t}",
        b.name,
        v.replace('.', ""),
        std::process::id()
    )
}

/// The engine the tests' own clients run on.
pub(crate) fn net() -> Net {
    static NET: OnceLock<Net> = OnceLock::new();
    NET.get_or_init(|| Net::own().unwrap()).clone()
}

/// A client config of `addr`, `v` and `id`, a clean session.
pub(crate) fn wcfg(addr: &str, v: &str, id: &str) -> Config {
    Config {
        address: addr.to_owned(),
        version: version(v),
        client_id: id.to_owned(),
        clean_start: true,
        ..Config::default()
    }
}

/// A client of `cfg`, failing the test when it cannot connect.
pub(crate) fn dial(cfg: Config, ctx: &Ctx) -> Client {
    Client::dial(&net(), cfg, ctx).unwrap_or_else(|e| panic!("dial: {e}"))
}

/// A context cancelled after `d`: a hang guard. It stops every call made with it.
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

/// Publishes `n` messages of `qos` under `topic`, numbered from `first`, their payloads their
/// numbers, and waits for each acknowledgement.
pub(crate) fn publish(c: &mut Client, ctx: &Ctx, topic: &str, qos: u8, first: usize, n: usize) {
    let mut tokens = Vec::new();
    for i in first..first + n {
        let m = Message {
            topic: format!("{topic}/{}", i % 7),
            qos,
            payload: i.to_string().into_bytes(),
            ..Message::default()
        };
        if let Some(t) = c.send(ctx, &m).unwrap_or_else(|e| panic!("send {i}: {e}")) {
            tokens.push(t);
        }
    }
    for t in tokens {
        c.wait(ctx, t).unwrap_or_else(|e| panic!("publish: {e}"));
    }
}

/// Publishes one message of QoS 1, waiting for its acknowledgement.
pub(crate) fn send(c: &mut Client, ctx: &Ctx, topic: &str, payload: &str) {
    let m = Message {
        topic: topic.to_owned(),
        qos: 1,
        payload: payload.as_bytes().to_vec(),
        ..Message::default()
    };
    c.publish(ctx, &m)
        .unwrap_or_else(|e| panic!("publish {topic}: {e}"));
}

/// The client's next message within `d`, acknowledged; `None` when none came.
pub(crate) fn next(c: &mut Client, ctx: &Ctx, d: Duration) -> Option<Message> {
    let until = Instant::now() + d;
    loop {
        match c.poll(ctx, until) {
            Ok(Some(m)) => {
                c.ack(&m).unwrap();
                return Some(m);
            }
            Ok(None) if Instant::now() >= until => return None,
            Ok(None) => {}
            Err(e) => panic!("the connection ended: {e}"),
        }
    }
}

/// The registry of the pipelines: the standard modules and `mqtt`'s.
pub(crate) fn registry() -> Registry {
    akit_sync_mqtt::register(Registry::standard())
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

/// A pipeline from the source `mqtt` of `params` (JSON) to the memory store `store`, with the
/// pipeline's `extra` members (JSON, each followed by a comma).
pub(crate) fn source_pipeline(
    dir: &Path,
    store: &str,
    params: &str,
    extra: &str,
) -> akit_config::sync::Sync {
    sync_config(
        dir,
        &format!(
            r#"{{"name": "p", "checkpoint_interval": "10ms", {extra}
            "source": {{"module": "mqtt", "params": {params}}},
            "sinks": [{{"name": "s", "batch": {{"max_records": 50, "max_wait": "1ms"}},
              "sink": {{"module": "memory", "params": {{"store": {store:?}, "max_records": 1000000}}}}}}]}}"#
        ),
    )
}

/// The records of the store by their payloads, counted.
pub(crate) fn payloads(store: &str) -> HashMap<String, usize> {
    let mut got = HashMap::new();
    for r in akit_sync::testconn::memory_store(store).records() {
        let p = match r.after.get("payload") {
            Some(Value::Bytes(b)) => String::from_utf8_lossy(b).into_owned(),
            Some(Value::String(s)) => s.clone(),
            _ => continue,
        };
        *got.entry(p).or_insert(0) += 1;
    }
    got
}

/// Waits until the store holds every payload from 0 to `n`.
pub(crate) fn wait_payloads(store: &str, n: usize) -> HashMap<String, usize> {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let got = payloads(store);
        let missing = (0..n).filter(|i| !got.contains_key(&i.to_string())).count();
        if missing == 0 {
            return got;
        }
        assert!(
            Instant::now() < deadline,
            "{missing} of {n} messages missing"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Waits until the store holds `payload`.
pub(crate) fn wait_payload(store: &str, payload: &str) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !payloads(store).contains_key(payload) {
        assert!(Instant::now() < deadline, "{payload} never written");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Applies `cfg` on a runtime of its own, which `crash`, when set, may kill, and waits for the
/// pipeline to run.
pub(crate) fn start(cfg: &akit_config::sync::Sync, crash: Option<CrashHook>) -> Runtime {
    let rt = Runtime::new(Options {
        registry: registry(),
        crash,
        ..Options::default()
    });
    rt.apply(Some(cfg)).unwrap();
    assert!(
        rt.wait(Duration::from_secs(60), |st| st
            .iter()
            .any(|s| s.state == "running")),
        "the pipeline is not running: {:?}",
        rt.status()
    );
    rt
}

/// Stops `rt`'s pipelines, letting them write what they hold.
pub(crate) fn close(rt: Runtime) {
    rt.close(Duration::from_secs(30));
}

/// Publishes to `topic/warm` until the pipeline writes it to `store`: the source has
/// subscribed. Its records are not the test's.
pub(crate) fn warm(c: &mut Client, ctx: &Ctx, topic: &str, store: &str) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !payloads(store).contains_key("warm") {
        assert!(Instant::now() < deadline, "the source never subscribed");
        send(c, ctx, &format!("{topic}/warm"), "warm");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A directory of the test's own, removed when dropped.
#[derive(Debug)]
pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub(crate) fn new(name: &str) -> TempDir {
        let d = std::env::temp_dir().join(format!(
            "akit-sync-mqtt-interop-{}-{name}",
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
