#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's InfluxDB (I211, fit's I220 and its `sync/influxdb`): the sink `influxdb`,
//! and what the `tdengine` sink (`akit-sync-tdengine`) shares with it.
//!
//! - [`InfluxSink`]: writes records as points of the line protocol to InfluxDB 2's
//!   `/api/v2/write` (org and bucket), 3's `/api/v3/write_lp` (database, `accept_partial=false`)
//!   or 1's `/write` (database and retention policy), gzipped, in requests of at most
//!   `max_request_bytes`. The measurement comes from a template, the tags and fields from the
//!   row's fields, the time from a field or the commit time, cut to the precision. A point is
//!   its series (measurement and tags) and its time: the same record written again is the same
//!   point, written over itself, so a batch written twice leaves each point once. Deletes are
//!   left out (or fail, as `deletes` says); a 408, 429 or 5xx is tried again with a backoff,
//!   and a batch the server refuses (400, 413, 422) is written again record by record to find
//!   the record refused, which fails for good.
//! - [`point`]: a record as a point ([`point::Mapping`]) and a point as a line
//!   ([`point::append_line`]), in InfluxDB 2's and 3's flavor, 1's, or TDengine's.
//! - [`rest`]: the client both sinks share (fit's `sync/internal/fibrest`): akio's asynchronous
//!   HTTP client on the role's engine ([`akit_sync::Registry::engine`]) or, when the pipeline
//!   runs without one (`akit sync run`), on an engine of the connection's own, made at the
//!   first request and stopped when the sink is dropped. The writer's thread waits for the
//!   answer (never an I/O thread), bounded by `timeout`, and gives up once its `Ctx` is done;
//!   an answer is read up to 1 MiB; redirects are not followed.
//!
//! The sink is added to the sync role's modules by [`register`], which `akit` calls where it
//! builds them (`akit::sync_registry`). Its params are read by akit-config
//! (`akit_config::sync::InfluxSink`, `crates/akit-config/src/sync/influxdb.rs`).
//!
//! Part of [akit](https://github.com/lesismal/akit); see `docs/dev-plan.md` for the iterations that
//! fill this crate in.

use std::sync::Arc;

use akit_config::sync::SinkModule;
use akit_sync::{Registry, Sink};

pub mod point;
pub mod rest;
mod sink;

pub use sink::{InfluxSink, MAX_RESPONSE_BYTES};

/// The module name of the sink.
pub const NAME: &str = "influxdb";

/// Adds the sink `influxdb` to `r`: the one line `akit` has for this crate.
#[must_use]
pub fn register(r: Registry) -> Registry {
    r.sink_of(NAME, |s, reg| match s {
        SinkModule::Influxdb(c) => Ok(Arc::new(InfluxSink::new(c, reg)?) as Arc<dyn Sink>),
        other => Err(format!("{:?} is not the influxdb sink", other.name())),
    })
}

#[cfg(test)]
mod tests;
