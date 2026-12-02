#![forbid(unsafe_code)]
//! akit as a library: its command line, [`main`], with the module lists its registry is made from
//! and the optional crates' packages given by the binary that calls it ([`Build`]). akit's own
//! binary (`src/bin/akit.rs`) gives [`standard()`], everything this crate is built with; one
//! [`build`] makes (`akit build`, I70, as fit's `fit build`) is the same with the `MODULES` of the
//! crates it was asked for besides, or with fewer of akit's own crates, whose Cargo features it
//! turns off (I215). A module crate registers nothing by itself: it exports `pub static MODULES:
//! &[akit_runtime::Info<akit_runtime::HandlerParams>]` at its root, which a build lists (decision
//! 003); `docs/modules.md` says how to write one. An optional crate exports an
//! [`akit_module::Package`]: its roles, commands, checks and Admin API endpoints (decision 045).
//!
//! With none of its features, this crate links none of the optional crates: the command line,
//! the Admin API, the config, the runtime and the listeners (`tests/no_optional_deps.rs`).
//!
//! Part of [akit](https://github.com/lesismal/akit); see `docs/dev-plan.md` for the iterations that
//! fill this crate in.

// The command line is `main.rs`, which other changes edit as the binary's root it was until I70.
#[path = "main.rs"]
mod cli;

pub mod build;
mod standard;

// What the command line's modules (`adapt.rs`) reach at the crate's root, where they were until I70.
use cli::{config_paths, flags};

pub use cli::main;
pub use standard::{Build, standard, standard_modules, standard_packages};
#[cfg(feature = "akit-sync")]
pub use standard::{SYNC, sync_registry};

// The crates a build's generated `main` and a module crate build on, and akit's own optional
// crates, re-exported for a `main` of its own.
#[cfg(feature = "akit-bittorrent")]
pub use akit_bittorrent;
#[cfg(feature = "akit-cache")]
pub use akit_cache;
#[cfg(feature = "akit-handler")]
pub use akit_handler;
#[cfg(feature = "akit-media")]
pub use akit_media;
#[cfg(feature = "akit-middleware")]
pub use akit_middleware;
pub use akit_module;
#[cfg(feature = "akit-plugin")]
pub use akit_plugin;
#[cfg(feature = "akit-proxy")]
pub use akit_proxy;
pub use akit_runtime;
#[cfg(feature = "akit-sync")]
pub use akit_sync;
#[cfg(feature = "akit-sync-http")]
pub use akit_sync_http;
#[cfg(feature = "akit-webdav")]
pub use akit_webdav;
#[cfg(feature = "akit-webrtc")]
pub use akit_webrtc;

/// akit's version: `AKIT_VERSION` when the build set it (scripts/dist.sh and the Dockerfile set the
/// release's tag, as fit's `-X main.version`), the crate's version otherwise.
pub const VERSION: &str = match option_env!("AKIT_VERSION") {
    Some(v) if !v.is_empty() => v,
    _ => env!("CARGO_PKG_VERSION"),
};
