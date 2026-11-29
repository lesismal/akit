//! The `wasm` sync modules' params (I172, fit's I165: `plugin/wasm/syncmodules.go`): the
//! transform, source and sink `wasm`, read with fit's fields, defaults and bounds, and the codec
//! `wasm`'s, read where a connector names it (I173, `sync/codec.rs`).
//!
//! What is left out is kept zero; the methods give fit's defaults for it. The plugin itself is
//! read and started by `akit-sync`, when the pipeline loads.

use std::time::Duration;

use crate::decode::{Decoder, Obj};
use crate::error::join_index;
use crate::json::{Kind, Node};
use crate::roles::{bytes, count, duration};
use crate::wasm::{DEFAULT_WASM_MAX_MEMORY_BYTES, MAX_WASM_MEMORY_BYTES};

/// fit's `DefaultSyncTimeout`: how long a transform's or a codec's call may run.
pub const DEFAULT_WASM_SYNC_TIMEOUT: Duration = Duration::from_secs(1);
/// fit's `DefaultSyncConnectorTimeout`: how long a source's poll or a sink's write may run.
pub const DEFAULT_WASM_CONNECTOR_TIMEOUT: Duration = Duration::from_secs(30);
/// fit's `DefaultSyncBatchRecords`: the most records a transform's call takes.
pub const DEFAULT_WASM_BATCH_RECORDS: usize = 256;
/// The most `batch_records` may be (fit's schema).
pub const MAX_WASM_BATCH_RECORDS: usize = 100_000;
/// The most `instances` a `wasm` transform may run (fit's schema).
pub const MAX_WASM_SYNC_INSTANCES: usize = 16;
/// The instances a `wasm` transform runs by default, at most: the CPUs, at most 4 (fit's
/// `maxSyncTransformInstances`).
pub const DEFAULT_WASM_SYNC_INSTANCES: usize = 4;
/// fit's `DefaultSyncMaxOutputBytes`: the most bytes a call may hand back.
pub const DEFAULT_WASM_MAX_OUTPUT_BYTES: u64 = 16 << 20;
/// fit's `DefaultSyncMaxResponseBytes`: the largest HTTP response a connector is given.
pub const DEFAULT_WASM_MAX_RESPONSE_BYTES: u64 = 4 << 20;
/// fit's `DefaultSyncPollInterval`: how long a source waits once it has caught up.
pub const DEFAULT_WASM_POLL_INTERVAL: Duration = Duration::from_secs(1);
/// The most a byte bound of these modules may be: what crosses comes from or goes into the
/// plugin's 32-bit memory, 4 GiB at most (rule 11; fit sets no bound).
pub const MAX_WASM_SYNC_BYTES: u64 = MAX_WASM_MEMORY_BYTES;

pub(crate) const SYNC_WASM_TRANSFORM_FIELDS: &[&str] = &[
    "path",
    "config",
    "instances",
    "batch_records",
    "timeout",
    "max_memory_bytes",
    "max_output_bytes",
];
pub(crate) const SYNC_WASM_CODEC_FIELDS: &[&str] = &[
    "path",
    "config",
    "timeout",
    "max_memory_bytes",
    "max_output_bytes",
];
pub(crate) const SYNC_WASM_SOURCE_FIELDS: &[&str] = &[
    "path",
    "config",
    "allow_hosts",
    "poll_interval",
    "timeout",
    "max_memory_bytes",
    "max_output_bytes",
    "max_response_bytes",
];
pub(crate) const SYNC_WASM_SINK_FIELDS: &[&str] = &[
    "path",
    "config",
    "allow_hosts",
    "timeout",
    "max_memory_bytes",
    "max_response_bytes",
];

fn or_dur(d: Duration, def: Duration) -> Duration {
    if d.is_zero() { def } else { d }
}

fn or_bytes(n: u64, def: u64) -> u64 {
    if n == 0 { def } else { n }
}

/// The transform `wasm`'s params (fit's `SyncTransform`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WasmTransform {
    /// `path` (required): the plugin, a WASI reactor that exports `akit_sync_transform`.
    pub path: String,
    /// `config`: a string the plugin reads (`request_get(5)`).
    pub config: String,
    /// `instances`: how many instances run a batch's calls at once; 0 for the CPUs, at most
    /// [`DEFAULT_WASM_SYNC_INSTANCES`].
    pub instances: usize,
    /// `batch_records`: the most records one call takes; 0 for
    /// [`DEFAULT_WASM_BATCH_RECORDS`].
    pub batch_records: usize,
    /// `timeout`: how long a call may run; zero for [`DEFAULT_WASM_SYNC_TIMEOUT`].
    pub timeout: Duration,
    /// `max_memory_bytes`: an instance's memory; 0 for 128 MiB.
    pub max_memory_bytes: u64,
    /// `max_output_bytes`: the records a call may hand back; 0 for 16 MiB.
    pub max_output_bytes: u64,
}

impl WasmTransform {
    /// `instances`, or the CPUs, at most 4.
    #[must_use]
    pub fn instances(&self) -> usize {
        if self.instances > 0 {
            return self.instances;
        }
        std::thread::available_parallelism()
            .map_or(1, std::num::NonZero::get)
            .min(DEFAULT_WASM_SYNC_INSTANCES)
    }

    /// `batch_records`, or its default.
    #[must_use]
    pub fn batch_records(&self) -> usize {
        if self.batch_records == 0 {
            DEFAULT_WASM_BATCH_RECORDS
        } else {
            self.batch_records
        }
    }

    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        or_dur(self.timeout, DEFAULT_WASM_SYNC_TIMEOUT)
    }

    /// `max_memory_bytes`, or its default.
    #[must_use]
    pub fn max_memory_bytes(&self) -> u64 {
        or_bytes(self.max_memory_bytes, DEFAULT_WASM_MAX_MEMORY_BYTES)
    }

    /// `max_output_bytes`, or its default.
    #[must_use]
    pub fn max_output_bytes(&self) -> u64 {
        or_bytes(self.max_output_bytes, DEFAULT_WASM_MAX_OUTPUT_BYTES)
    }
}

/// The codec `wasm`'s params (fit's `SyncCodec`): a plugin that exports `akit_sync_decode`,
/// `akit_sync_encode`, or both.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WasmCodec {
    /// `path` (required).
    pub path: String,
    /// `config`.
    pub config: String,
    /// `timeout`: zero for [`DEFAULT_WASM_SYNC_TIMEOUT`].
    pub timeout: Duration,
    /// `max_memory_bytes`: 0 for 128 MiB.
    pub max_memory_bytes: u64,
    /// `max_output_bytes`: 0 for 16 MiB.
    pub max_output_bytes: u64,
}

impl WasmCodec {
    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        or_dur(self.timeout, DEFAULT_WASM_SYNC_TIMEOUT)
    }

    /// `max_memory_bytes`, or its default.
    #[must_use]
    pub fn max_memory_bytes(&self) -> u64 {
        or_bytes(self.max_memory_bytes, DEFAULT_WASM_MAX_MEMORY_BYTES)
    }

    /// `max_output_bytes`, or its default.
    #[must_use]
    pub fn max_output_bytes(&self) -> u64 {
        or_bytes(self.max_output_bytes, DEFAULT_WASM_MAX_OUTPUT_BYTES)
    }
}

/// The source `wasm`'s params (fit's `SyncSource`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WasmSource {
    /// `path` (required): the plugin, a WASI reactor that exports `akit_sync_poll`.
    pub path: String,
    /// `config`.
    pub config: String,
    /// `allow_hosts`: the hosts its HTTP requests may go to (a host, `host:port` or
    /// `*.domain`); none when empty.
    pub allow_hosts: Vec<String>,
    /// `poll_interval`: zero for [`DEFAULT_WASM_POLL_INTERVAL`].
    pub poll_interval: Duration,
    /// `timeout`: how long a poll may run; zero for [`DEFAULT_WASM_CONNECTOR_TIMEOUT`].
    pub timeout: Duration,
    /// `max_memory_bytes`: 0 for 128 MiB.
    pub max_memory_bytes: u64,
    /// `max_output_bytes`: 0 for 16 MiB.
    pub max_output_bytes: u64,
    /// `max_response_bytes`: 0 for 4 MiB.
    pub max_response_bytes: u64,
}

impl WasmSource {
    /// `poll_interval`, or its default.
    #[must_use]
    pub fn poll_interval(&self) -> Duration {
        or_dur(self.poll_interval, DEFAULT_WASM_POLL_INTERVAL)
    }

    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        or_dur(self.timeout, DEFAULT_WASM_CONNECTOR_TIMEOUT)
    }

    /// `max_memory_bytes`, or its default.
    #[must_use]
    pub fn max_memory_bytes(&self) -> u64 {
        or_bytes(self.max_memory_bytes, DEFAULT_WASM_MAX_MEMORY_BYTES)
    }

    /// `max_output_bytes`, or its default.
    #[must_use]
    pub fn max_output_bytes(&self) -> u64 {
        or_bytes(self.max_output_bytes, DEFAULT_WASM_MAX_OUTPUT_BYTES)
    }

    /// `max_response_bytes`, or its default.
    #[must_use]
    pub fn max_response_bytes(&self) -> u64 {
        or_bytes(self.max_response_bytes, DEFAULT_WASM_MAX_RESPONSE_BYTES)
    }
}

/// The sink `wasm`'s params (fit's `SyncSink`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WasmSink {
    /// `path` (required): the plugin, a WASI reactor that exports `akit_sync_write`.
    pub path: String,
    /// `config`.
    pub config: String,
    /// `allow_hosts`, as the source's.
    pub allow_hosts: Vec<String>,
    /// `timeout`: how long a write may run; zero for [`DEFAULT_WASM_CONNECTOR_TIMEOUT`].
    pub timeout: Duration,
    /// `max_memory_bytes`: 0 for 128 MiB.
    pub max_memory_bytes: u64,
    /// `max_response_bytes`: 0 for 4 MiB.
    pub max_response_bytes: u64,
}

impl WasmSink {
    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        or_dur(self.timeout, DEFAULT_WASM_CONNECTOR_TIMEOUT)
    }

    /// `max_memory_bytes`, or its default.
    #[must_use]
    pub fn max_memory_bytes(&self) -> u64 {
        or_bytes(self.max_memory_bytes, DEFAULT_WASM_MAX_MEMORY_BYTES)
    }

    /// `max_response_bytes`, or its default.
    #[must_use]
    pub fn max_response_bytes(&self) -> u64 {
        or_bytes(self.max_response_bytes, DEFAULT_WASM_MAX_RESPONSE_BYTES)
    }
}

/// An empty params object, for a module whose params are left out: `path` is then missing.
pub(super) fn empty(off: usize) -> Node {
    Node {
        off,
        kind: Kind::Object(Vec::new()),
    }
}

/// `params`, or `empty` for none.
pub(super) fn params_of<'n>(params: Option<&'n Node>, empty: &'n Node) -> &'n Node {
    match params {
        Some(n) if !matches!(n.kind, Kind::Null) => n,
        _ => empty,
    }
}

/// `path`, required and not empty.
fn path(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> String {
    let Some(v) = o.require(d, "path") else {
        return String::new();
    };
    let at = o.at("path");
    let p = d.string(v, &at).unwrap_or_default();
    if p.is_empty() && matches!(v.kind, Kind::Str(_)) {
        d.error(v.off, &at, "the plugin's path is empty");
    }
    p
}

fn config(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> String {
    o.take("config")
        .and_then(|v| d.string(v, &o.at("config")))
        .unwrap_or_default()
}

/// A byte bound, at most [`MAX_WASM_SYNC_BYTES`].
fn byte_bound(d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str) -> u64 {
    let off = o.key_off(key);
    let n = bytes(d, o, key);
    if n > MAX_WASM_SYNC_BYTES {
        d.error(
            off.unwrap_or(o.off),
            &o.at(key),
            format!("is more than 4 GiB ({MAX_WASM_SYNC_BYTES})"),
        );
        return 0;
    }
    n
}

/// `allow_hosts`: hosts, none empty or `*` (fit's `allowHosts`).
fn allow_hosts(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> Vec<String> {
    let Some(v) = o.take("allow_hosts") else {
        return Vec::new();
    };
    let at = o.at("allow_hosts");
    let mut hosts = Vec::new();
    for (i, (off, h)) in d.strings(v, &at).into_iter().enumerate() {
        if h.is_empty() || h == "*" {
            d.error(off, &join_index(&at, i), format!("{h:?} names no host"));
        } else {
            hosts.push(h);
        }
    }
    hosts
}

/// The transform `wasm`'s params.
pub(super) fn transform(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> WasmTransform {
    let none = empty(off);
    let Some(mut o) = d.object(params_of(params, &none), pp) else {
        return WasmTransform::default();
    };
    let t = WasmTransform {
        path: path(d, &mut o),
        config: config(d, &mut o),
        instances: count(
            d,
            &mut o,
            "instances",
            i64::try_from(MAX_WASM_SYNC_INSTANCES).unwrap_or(i64::MAX),
        ),
        batch_records: count(
            d,
            &mut o,
            "batch_records",
            i64::try_from(MAX_WASM_BATCH_RECORDS).unwrap_or(i64::MAX),
        ),
        timeout: duration(d, &mut o, "timeout"),
        max_memory_bytes: byte_bound(d, &mut o, "max_memory_bytes"),
        max_output_bytes: byte_bound(d, &mut o, "max_output_bytes"),
    };
    o.finish(d, SYNC_WASM_TRANSFORM_FIELDS, &[]);
    t
}

/// The source `wasm`'s params.
pub(super) fn source(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> WasmSource {
    let none = empty(off);
    let Some(mut o) = d.object(params_of(params, &none), pp) else {
        return WasmSource::default();
    };
    let s = WasmSource {
        path: path(d, &mut o),
        config: config(d, &mut o),
        allow_hosts: allow_hosts(d, &mut o),
        poll_interval: duration(d, &mut o, "poll_interval"),
        timeout: duration(d, &mut o, "timeout"),
        max_memory_bytes: byte_bound(d, &mut o, "max_memory_bytes"),
        max_output_bytes: byte_bound(d, &mut o, "max_output_bytes"),
        max_response_bytes: byte_bound(d, &mut o, "max_response_bytes"),
    };
    o.finish(d, SYNC_WASM_SOURCE_FIELDS, &[]);
    s
}

/// The sink `wasm`'s params.
pub(super) fn sink(d: &mut Decoder<'_>, params: Option<&Node>, off: usize, pp: &str) -> WasmSink {
    let none = empty(off);
    let Some(mut o) = d.object(params_of(params, &none), pp) else {
        return WasmSink::default();
    };
    let s = WasmSink {
        path: path(d, &mut o),
        config: config(d, &mut o),
        allow_hosts: allow_hosts(d, &mut o),
        timeout: duration(d, &mut o, "timeout"),
        max_memory_bytes: byte_bound(d, &mut o, "max_memory_bytes"),
        max_response_bytes: byte_bound(d, &mut o, "max_response_bytes"),
    };
    o.finish(d, SYNC_WASM_SINK_FIELDS, &[]);
    s
}

/// The codec `wasm`'s params (I173: read where a connector names it).
pub(super) fn codec(d: &mut Decoder<'_>, params: Option<&Node>, off: usize, pp: &str) -> WasmCodec {
    let none = empty(off);
    let Some(mut o) = d.object(params_of(params, &none), pp) else {
        return WasmCodec::default();
    };
    let c = WasmCodec {
        path: path(d, &mut o),
        config: config(d, &mut o),
        timeout: duration(d, &mut o, "timeout"),
        max_memory_bytes: byte_bound(d, &mut o, "max_memory_bytes"),
        max_output_bytes: byte_bound(d, &mut o, "max_output_bytes"),
    };
    o.finish(d, SYNC_WASM_CODEC_FIELDS, &[]);
    c
}
