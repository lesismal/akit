#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! fit's BitTorrent roles on akio-bittorrent (the BitTorrent track, I150–I159, decision 042):
//! `bittorrent.tracker` ([`tracker`], I151), answering announces and scrapes over HTTP through the
//! routes' `bt_tracker` handler and over UDP on its own `listen`, on akio-bittorrent's
//! `TrackerServer`; and `bittorrent.client` ([`client`], I152), downloading and seeding the
//! torrents kept in its `data_dir` on akio-bittorrent's `Client`; their Admin API endpoints
//! below `/bittorrent/` ([`admin`], I157).
//!
//! [`MODULES`] lists the handlers for akit's registry; the roles are [`akit_roles::host::Info`]s
//! the binary registers.
//!
//! Part of [akit](https://github.com/lesismal/akit); see `docs/dev-plan.md` for the iterations that
//! fill this crate in.

pub mod admin;
mod cli;
pub mod client;
pub mod tracker;

use akit_runtime::{HandlerParams, Info};

/// The handler modules of this crate, for [`akit_runtime::Registry::new`]: `bt_tracker` (I151),
/// `bt_publish` (I156) and `bt_stream` (I155).
pub static MODULES: &[Info<HandlerParams>] = &[
    Info::handler(
        "http.handlers.bt_tracker",
        "Serves the bittorrent.tracker role's HTTP announces and scrapes (BEP 3, 23, 7 and 48): a request whose path ends in announce is an announce, and one ending in scrape a scrape, whatever comes before. Refusals are answered 200 with a failure reason; 503 while the role does not run.",
        tracker::new_handler,
    ),
    Info::handler(
        "http.handlers.bt_publish",
        "Serves the bittorrent.client role's publish entries: / or index.json their index in JSON, <id>.torrent a .torrent file, <id>.magnet a magnet link; 503 while no client runs. publish names the entries served, every entry when left out.",
        client::publish_handler::new,
    ),
    Info::handler(
        "http.handlers.bt_stream",
        "Serves a file of a torrent of the bittorrent.client role with Range while it downloads, the ranges asked for first, and adds a torrent by magnet link on the fly.",
        client::stream::new,
    ),
];

/// The `bittorrent.client` role.
pub use client::CLIENT;
/// The `bittorrent.tracker` role.
pub use tracker::TRACKER;

/// What the BitTorrent roles add to akit (I215): the roles, `akit bt`, and their Admin API
/// endpoints below `/bittorrent/` ([`admin`]), whose `.torrent` uploads stream their bodies in.
pub const PACKAGE: akit_module::Package = akit_module::Package {
    capabilities: &["bittorrent", "bittorrent.tracker_api"],
    roles: &[TRACKER, CLIENT],
    commands: &[akit_module::Command {
        name: "bt",
        help: "  bt         see and steer a running akit's BitTorrent client, through its\n             Admin API\n",
        run: cli::bt,
    }],
    admin: Some(|s| {
        s.opts.endpoints.push(admin::endpoint(s.apis.clone()));
        s.opts.streamed.push(admin::PREFIX);
        Ok(None)
    }),
    ..akit_module::Package::new("akit-bittorrent")
};
