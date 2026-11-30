#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's TDengine (I211, fit's I220 and its `sync/tdengine`): the sink `tdengine`.
//!
//! [`TdengineSink`] writes records to TDengine 3 through taosAdapter's REST interface:
//!
//! - mode `schemaless` (the default): InfluxDB's line protocol in TDengine's flavor (`i64`,
//!   `u64`, `f64`) to `/influxdb/v1/write?db=...&precision=...`, TDengine making the super
//!   tables (the measurement), subtables (its tags) and columns as they are first written;
//! - mode `sql`: `INSERT INTO db.sub USING db.stable (tags) TAGS (...) (ts, columns) VALUES
//!   (...)`, a clause a record, to `/rest/sql`, the subtable named by a template or by `t_` and
//!   the MD5 of the series, made at its first row; the super table is the user's.
//!
//! A row is its subtable and its timestamp: a record written again writes the same row over
//! itself, so a batch written twice leaves each row once. Deletes are left out (or fail, as
//! `deletes` says). TDengine's errors come as HTTP 500 with `[0xNNNN]` (schemaless) or 200 with
//! `code` (`/rest/sql`): a code about what was sent (0x216, 0x2600-0x26ff but a table or
//! database missing, 0x3000-0x3fff) is a refusal, the batch then written again record by record
//! to find the record refused, which fails for good; any other error, a 408, 429 or 5xx, is
//! tried again with a backoff, then by the pipeline.
//!
//! The requests go through `akit-sync-influxdb`'s client ([`akit_sync_influxdb::rest`]), on
//! the role's engine or one of the sink's own; the record-to-row mapping is the influxdb sink's
//! ([`akit_sync_influxdb::point`]), as fit's tdengine package uses its influxdb one.
//!
//! The sink is added to the sync role's modules by [`register`], which `akit` calls where it
//! builds them (`akit::sync_registry`). Its params are read by akit-config
//! (`akit_config::sync::TdengineSink`, `crates/akit-config/src/sync/tdengine.rs`).
//!
//! Part of [akit](https://github.com/lesismal/akit); see `docs/dev-plan.md` for the iterations that
//! fill this crate in.

use std::sync::Arc;

use akit_config::sync::SinkModule;
use akit_sync::{Registry, Sink};

mod sink;

pub use sink::{MAX_RESPONSE_BYTES, TdengineSink, refused};

/// The module name of the sink.
pub const NAME: &str = "tdengine";

/// Adds the sink `tdengine` to `r`: the one line `akit` has for this crate.
#[must_use]
pub fn register(r: Registry) -> Registry {
    r.sink_of(NAME, |s, reg| match s {
        SinkModule::Tdengine(c) => Ok(Arc::new(TdengineSink::new(c, reg)?) as Arc<dyn Sink>),
        other => Err(format!("{:?} is not the tdengine sink", other.name())),
    })
}

#[cfg(test)]
mod tests;
