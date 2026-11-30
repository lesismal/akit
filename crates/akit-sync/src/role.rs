//! The sync role (fit's `app` registration in `sync/runtime.go`): `akit run` starts it with a
//! config that sets `sync`, applies each config to it, and stops it with one that leaves it out.

use std::sync::Arc;
use std::time::Duration;

use akit_config::Config;
use akit_roles::host::{Api, Host, Info, MetricsFn, Role};

use crate::connector::Registry;
use crate::runtime::{Options, Runtime};

/// The role `sync`, for `akit run`'s host: its runtime is its [`Role::api`], an
/// `Arc<Runtime>`. Its modules are [`Registry::standard`]'s; `akit` runs the role through
/// [`role`] instead, with the connectors of the crates of their own added (I173).
pub const SYNC: Info = Info {
    id: "sync",
    set: |c| c.sync.is_some(),
    new: |h| Ok(role(&h, Registry::standard())),
};

/// The role `sync` on `h`, its modules `registry`'s, the role's engine added to it: what
/// [`SYNC`] makes, with the registry of its caller's (`akit::sync_registry`, I173).
#[must_use]
pub fn role(h: &Host, registry: Registry) -> Box<dyn Role> {
    Box::new(SyncRole::new(h, registry))
}

struct SyncRole {
    rt: Arc<Runtime>,
}

impl SyncRole {
    fn new(h: &Host, registry: Registry) -> SyncRole {
        SyncRole {
            rt: Arc::new(Runtime::new(Options {
                registry: registry.engine(Arc::clone(&h.engine)),
                stop_timeout: h.drain,
                ..Options::default()
            })),
        }
    }
}

impl Role for SyncRole {
    fn apply(&mut self, config: &Config) -> Result<(), String> {
        self.rt.apply(config.sync.as_ref())
    }

    fn stop(&mut self, grace: Duration) {
        self.rt.close(grace);
    }

    /// The pipelines' `akit_sync_*` families (I196, fit's `role.WriteMetrics`).
    fn metrics(&self) -> Option<MetricsFn> {
        let rt = Arc::clone(&self.rt);
        Some(Arc::new(move |out: &mut Vec<u8>| {
            let mut w = akit_observe::metrics::TextWriter::new(std::mem::take(out));
            rt.write_metrics(&mut w);
            *out = w.out;
        }))
    }

    fn api(&self) -> Option<Api> {
        let api: Api = Arc::clone(&self.rt) as Api;
        Some(api)
    }
}
