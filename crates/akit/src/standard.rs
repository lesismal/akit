//! What akit's own binary is built with (I215, fit's `modules/standard` and `app/standard`):
//! the module lists and the packages of the optional crates this crate is built with, each
//! behind its Cargo feature of the same name. `akit build -without <crate>` turns that feature
//! off, so that the binary links none of the crate's code. Here too is what joins two optional
//! crates that do not link each other: the sync role with its connectors' crates, and the
//! cluster with the assistant.

use akit_module::Package;
use akit_runtime::{HandlerParams, Info};

#[cfg(all(feature = "akit-cluster", feature = "akit-assistant"))]
mod assistant_cluster;

/// The modules and packages an akit is built with: what [`crate::main`] is given.
#[derive(Debug, Clone, Default)]
pub struct Build {
    /// The module lists its registry is made from (decision 003): akit's own crates', then the
    /// `MODULES` of the crates `akit build -with` names.
    pub modules: Vec<&'static [Info<HandlerParams>]>,
    /// The optional crates' packages, in the order their roles are applied and their commands
    /// listed (`akit_module`).
    pub packages: Vec<Package>,
}

impl Build {
    /// The roles of every package, in order.
    #[must_use]
    pub fn roles(&self) -> Vec<akit_roles::host::Info> {
        self.packages
            .iter()
            .flat_map(|p| p.roles.iter().copied())
            .collect()
    }

    /// What this binary was built with, fit's `builtRoles`, which the console's `GET
    /// /api/workbench` sends as `built` (I214): the IDs of the packages' roles, then their
    /// capabilities (fit's `module.AdminExtensions`'), each once. The workbench hides the pages
    /// of a feature not listed (I215: a build without a crate hides its pages).
    #[must_use]
    pub fn built(&self) -> Vec<&'static str> {
        let mut ids: Vec<&'static str> = self.roles().iter().map(|r| r.id).collect();
        for cap in self
            .packages
            .iter()
            .flat_map(|p| p.capabilities.iter().copied())
        {
            if !ids.contains(&cap) {
                ids.push(cap);
            }
        }
        ids
    }

    /// Whether a package named `name` is built in.
    #[must_use]
    pub fn has(&self, name: &str) -> bool {
        self.packages.iter().any(|p| p.name == name)
    }
}

/// The module lists of akit's own crates this crate is built with, in the order of
/// [`crate::build::STANDARD`].
// One push a feature: a `vec![]` cannot leave out what a feature turns off.
#[allow(clippy::vec_init_then_push)]
#[must_use]
pub fn standard_modules() -> Vec<&'static [Info<HandlerParams>]> {
    #[allow(unused_mut)]
    let mut m: Vec<&'static [Info<HandlerParams>]> = Vec::new();
    #[cfg(feature = "akit-handler")]
    m.push(akit_handler::MODULES);
    #[cfg(feature = "akit-middleware")]
    m.push(akit_middleware::MODULES);
    #[cfg(feature = "akit-cache")]
    m.push(akit_cache::MODULES);
    #[cfg(feature = "akit-plugin")]
    m.push(akit_plugin::MODULES);
    #[cfg(feature = "akit-proxy")]
    m.push(akit_proxy::MODULES);
    #[cfg(feature = "akit-webrtc")]
    m.push(akit_webrtc::MODULES);
    // I151: bt_tracker.
    #[cfg(feature = "akit-bittorrent")]
    m.push(akit_bittorrent::MODULES);
    // I123: the streaming role's handlers.
    #[cfg(feature = "akit-media")]
    m.push(akit_media::MODULES);
    // I178: sync_ingest, which feeds a sync pipeline's http source.
    #[cfg(feature = "akit-sync-http")]
    m.push(akit_sync_http::MODULES);
    // I216: webdav.
    #[cfg(feature = "akit-webdav")]
    m.push(akit_webdav::MODULES);
    m
}

/// The packages of the optional crates this crate is built with, in the order their roles are
/// applied: media_auth's policies before the roles that name them, the media libraries before
/// the streaming role's channels that play them (I121, I141, I145).
#[allow(clippy::vec_init_then_push)]
#[must_use]
pub fn standard_packages() -> Vec<Package> {
    #[allow(unused_mut)]
    let mut p: Vec<Package> = Vec::new();
    #[cfg(feature = "akit-media")]
    p.push(akit_media::PACKAGE);
    #[cfg(feature = "akit-tunnel")]
    p.push(akit_tunnel::PACKAGE);
    #[cfg(feature = "akit-llm")]
    p.push(akit_llm::PACKAGE);
    #[cfg(feature = "akit-webrtc")]
    p.push(akit_webrtc::PACKAGE);
    #[cfg(feature = "akit-bittorrent")]
    p.push(akit_bittorrent::PACKAGE);
    #[cfg(feature = "akit-sync")]
    p.push(SYNC_PACKAGE);
    #[cfg(feature = "akit-cache")]
    p.push(akit_cache::admin::PACKAGE);
    #[cfg(feature = "akit-cluster")]
    p.push(akit_cluster::PACKAGE);
    #[cfg(all(feature = "akit-cluster", feature = "akit-assistant"))]
    p.push(assistant_cluster::PACKAGE);
    #[cfg(feature = "akit-assistant")]
    p.push(akit_assistant::attach::PACKAGE);
    // I218: the webdav shares at /webdav, their metrics, the capability `webdav`.
    #[cfg(feature = "akit-webdav")]
    p.push(akit_webdav::PACKAGE);
    p
}

/// Everything this crate is built with: what akit's binary runs.
#[must_use]
pub fn standard() -> Build {
    Build {
        modules: standard_modules(),
        packages: standard_packages(),
    }
}

/// The sync role's modules: akit-sync's own, and each connector crate's (I173). A connector
/// crate (`akit-sync-<name>`) adds its line here, its `register`; `akit run` runs the role with
/// these modules, and `akit validate`, `run` and its reloads check a config's `sync` against
/// them.
#[cfg(feature = "akit-sync")]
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
    #[cfg(feature = "akit-sync-http")]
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
#[cfg(feature = "akit-sync")]
pub const SYNC: akit_roles::host::Info = akit_roles::host::Info {
    id: akit_sync::SYNC.id,
    set: akit_sync::SYNC.set,
    new: |h| Ok(akit_sync::role(&h, sync_registry())),
};

/// The sync role (I170) with [`sync_registry`]'s modules: the role, `akit sync`, the check of a
/// config's `sync` against the modules (fit's `fitsync.Check`), and its Admin API endpoints
/// below `/sync/` (I195).
#[cfg(feature = "akit-sync")]
const SYNC_PACKAGE: Package = Package {
    capabilities: &[akit_sync::CAP_SYNC],
    roles: &[SYNC],
    commands: &[akit_module::Command {
        name: "sync",
        help: "  sync       run one pipeline of the config's sync on its own, a job to its\n             end (akit sync run)\n",
        run: |args| akit_sync::command(args, sync_registry),
    }],
    check: Some(|c| akit_sync::check(c.sync.as_ref(), &sync_registry())),
    admin: Some(|s| {
        akit_sync::add_admin(s, sync_registry());
        Ok(None)
    }),
    ..Package::new("akit-sync")
};
