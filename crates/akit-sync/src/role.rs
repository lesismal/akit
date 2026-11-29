//! The sync role (fit's `app` registration in `sync/runtime.go`): `akit run` starts it with a
//! config that sets `sync`, applies each config to it, and stops it with one that leaves it out.

use std::sync::Arc;
use std::time::Duration;

use akit_config::Config;
use akit_roles::host::{Api, Host, Info, Role};

use crate::connector::Registry;
use crate::runtime::{Options, Runtime};

/// The role `sync`, for `akit run`'s host: its runtime is its [`Role::api`], an
/// `Arc<Runtime>`.
pub const SYNC: Info = Info {
    id: "sync",
    set: |c| c.sync.is_some(),
    new: |h| Ok(Box::new(SyncRole::new(&h))),
};

struct SyncRole {
    rt: Arc<Runtime>,
}

impl SyncRole {
    fn new(h: &Host) -> SyncRole {
        SyncRole {
            rt: Arc::new(Runtime::new(Options {
                registry: Registry::standard().engine(Arc::clone(&h.engine)),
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

    fn api(&self) -> Option<Api> {
        let api: Api = Arc::clone(&self.rt) as Api;
        Some(api)
    }
}
