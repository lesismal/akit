#![forbid(unsafe_code)]
//! akit as a library: its command line, [`main`], with the module lists its registry is made from
//! given by the binary that calls it. akit's own binary (`src/bin/akit.rs`) gives [`STANDARD`]; one
//! [`build`] makes (`akit build`, I70, as fit's `fit build`) is the same with the `MODULES` of the
//! crates it was asked for besides, or fewer of akit's own. A module crate registers nothing by
//! itself: it exports `pub static MODULES: &[akit_runtime::Info<akit_runtime::HandlerParams>]`
//! at its root, which a build lists (decision 003); `docs/modules.md` says how to write one.
//!
//! Part of [akit](https://github.com/lesismal/akit); see `docs/dev-plan.md` for the iterations that
//! fill this crate in.

// The command line is `main.rs`, which other changes edit as the binary's root it was until I70.
#[path = "main.rs"]
mod cli;

pub mod build;

// What the command line's modules (`adapt.rs`) reach at the crate's root, where they were until I70.
use cli::{config_paths, flags};

use akit_runtime::{HandlerParams, Info};

pub use cli::main;

// akit's own module crates, which `STANDARD` lists and a build's generated `main` names through
// these, and the module traits and registry a module crate builds on.
pub use akit_bittorrent;
pub use akit_cache;
pub use akit_handler;
pub use akit_media;
pub use akit_middleware;
pub use akit_plugin;
pub use akit_proxy;
pub use akit_runtime;
pub use akit_sync;
pub use akit_sync_http;
pub use akit_webrtc;

/// akit's version: `AKIT_VERSION` when the build set it (scripts/dist.sh and the Dockerfile set the
/// release's tag, as fit's `-X main.version`), the crate's version otherwise.
pub const VERSION: &str = match option_env!("AKIT_VERSION") {
    Some(v) if !v.is_empty() => v,
    _ => env!("CARGO_PKG_VERSION"),
};

/// The module lists of akit's own crates, which akit's binary registers, as do the binaries a
/// build makes unless told to leave some out ([`build::STANDARD`] names them, in this order).
pub const STANDARD: &[&[Info<HandlerParams>]] = &[
    akit_handler::MODULES,
    akit_middleware::MODULES,
    akit_cache::MODULES,
    akit_plugin::MODULES,
    akit_proxy::MODULES,
    akit_webrtc::MODULES,
    // I151: bt_tracker.
    akit_bittorrent::MODULES,
    // I123: the streaming role's handlers.
    akit_media::MODULES,
    // I178: sync_ingest, which feeds a sync pipeline's http source.
    akit_sync_http::MODULES,
];

/// What this binary was built with, fit's `builtRoles`, which the console's `GET /api/workbench`
/// sends as `built` (I214): the IDs of [`ROLES`], then the capabilities of the Admin API's
/// parts a build may leave out (fit's `module.AdminExtensions`). The workbench hides the pages of
/// a feature not listed, as WebDAV's until akit serves it.
#[must_use]
pub fn built() -> Vec<&'static str> {
    let mut ids: Vec<&'static str> = ROLES.iter().map(|r| r.id).collect();
    for cap in [
        akit_admin::node::CAP_CACHE,
        akit_admin::node::CAP_CACHE_PREFIX,
        akit_admin::node::CAP_SYNC,
    ] {
        if !ids.contains(&cap) {
            ids.push(cap);
        }
    }
    ids
}

/// The roles of fit's config that akit runs (I100: the host; the tunnel's and the LLM feature's
/// roles join it with their iterations, I101-I109). A config that sets another role's member is
/// refused by `run`, which `validate` still checks.
pub const ROLES: &[akit_roles::host::Info] = &[
    // I121: media_auth's policies, before the roles that name them.
    akit_media::role::MEDIA_AUTH,
    // I141: the media libraries, before the handlers that serve them and the streaming role's
    // channels (I145) that play them.
    akit_media::library::MEDIA_LIBRARY,
    // I122: the streaming role.
    akit_media::streaming::STREAMING,
    // I101: the tunnel's roles.
    akit_tunnel::HUB,
    akit_tunnel::NODE,
    akit_tunnel::PROXY,
    // I105-I107: the LLM feature's roles.
    akit_llm::hub::HUB,
    akit_llm::node::NODE,
    akit_llm::proxy::PROXY,
    // I111: the TURN server; I113: the media server of whip and whep.
    akit_webrtc::TURN,
    akit_webrtc::MEDIA,
    // I114: the media proxy of webrtc_proxy.
    akit_webrtc::PROXY,
    // I151, I152: the BitTorrent tracker and client.
    akit_bittorrent::TRACKER,
    akit_bittorrent::CLIENT,
    // I170: the sync role's pipelines, with the connectors of their own crates (I173).
    SYNC,
];

/// The sync role's modules: akit-sync's own, and each connector crate's (I173). A connector
/// crate (`akit-sync-<name>`) adds its line here, its `register`; `akit run` runs the role with
/// these modules, and `akit validate`, `run` and its reloads check a config's `sync` against
/// them.
#[must_use]
pub fn sync_registry() -> akit_sync::Registry {
    let r = akit_sync::Registry::standard();
    // I173: the source and the sink `file`.
    let r = akit_sync_file::register(r);
    // I175: the sink `elasticsearch`.
    let r = akit_sync_elasticsearch::register(r);
    // I193: the source and the sink `redis`.
    let r = akit_sync_redis::register(r);
    // I189, I190: the source and the sink `mongo`.
    let r = akit_sync_mongo::register(r);
    // I191, I192: the source and the sink `kafka`.
    let r = akit_sync_kafka::register(r);
    // I192b: the source `tidb` (TiCDC's changefeed to Kafka, after a snapshot at a TS).
    let r = akit_sync_tidb::register(r);
    // I205: the source and the sink `mqtt`.
    let r = akit_sync_mqtt::register(r);
    // I204: the source and the sink `pulsar`.
    let r = akit_sync_pulsar::register(r);
    // I207, I208: the source and the sink `mssql`.
    let r = akit_sync_mssql::register(r);
    // I181: the source `mysql`.
    let r = akit_sync_mysql::register(r);
    // I177: the source and the sink `clickhouse`.
    let r = akit_sync_clickhouse::register(r);
    // I178: the source and the sink `http`.
    let r = akit_sync_http::register(r);
    // I194: the source and the sink `s3`.
    let r = akit_sync_s3::register(r);
    // I209: the source and the sink `doris` (Apache Doris and StarRocks).
    let r = akit_sync_doris::register(r);
    // I210: the sink `loki`.
    let r = akit_sync_loki::register(r);
    // I210: the sink `otlp_logs`.
    let r = akit_sync_otlp::register(r);
    // I185: the source `postgres`.
    let r = akit_sync_postgres::register(r);
    // I211: the sink `influxdb`.
    let r = akit_sync_influxdb::register(r);
    // I211: the sink `tdengine`.
    let r = akit_sync_tdengine::register(r);
    // I212: the sink `qdrant`.
    let r = akit_sync_qdrant::register(r);
    // I212: the sink `milvus`.
    let r = akit_sync_milvus::register(r);
    // I203: the source and the sink `nats`.
    let r = akit_sync_nats::register(r);
    // I212 (fit's I221): the transform `embed`.
    let r = akit_sync_embed::register(r);
    // I202: the source and the sink `rabbitmq`.
    akit_sync_rabbitmq::register(r)
}

/// The role `sync` (I170) with [`sync_registry`]'s modules.
pub const SYNC: akit_roles::host::Info = akit_roles::host::Info {
    id: akit_sync::SYNC.id,
    set: akit_sync::SYNC.set,
    new: |h| Ok(akit_sync::role(&h, sync_registry())),
};
