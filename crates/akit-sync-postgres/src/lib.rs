#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's PostgreSQL (fit's `sync/postgres`): its client, [`wire`] (I184, fit's I177
//! and its `sync/postgres/wire`), and the source `postgres` ([`PgSource`], I185, fit's I178),
//! which follows a logical replication slot with pgoutput and confirms to the slot only what
//! every sink has, after reading the tables whole from a snapshot exported where the stream
//! starts (I186, fit's I179), and reads a job's snapshot in chunks. The sink (I187) builds on
//! them.
//!
//! A connection is blocking and lives on a pipeline's thread (a source's, a sink's writer), never
//! an akio I/O thread: it reads and writes an akio connection through akit-sync-net's
//! [`Io`](akit_sync_net::Io), each wait bounded by a timeout and ended by the pipeline's
//! [`Ctx`](akit_sync::Ctx).
//!
//! The connector is added to the sync role's modules by [`register`], which `akit` calls where it
//! builds them (`akit::sync_registry`); its params are read by akit-config
//! (`akit_config::sync::PostgresSource` and `PostgresSink`, `crates/akit-config/src/sync/postgres.rs`).
//!
//! Part of [akit](https://github.com/lesismal/akit); see `docs/dev-plan.md` for the iterations that
//! fill this crate in.

use std::sync::Arc;

use akit_config::sync::{SinkModule, Source as SourceConf};
use akit_sync::{Registry, Sink, Source};

mod conn;
mod sink;
mod sink_values;
mod source;
pub mod wire;

#[cfg(test)]
mod sink_fake;
#[cfg(test)]
mod sink_tests;

pub use sink::{MAX_PARAMS, PgSink, permanent};
pub use sink_values::{ident, param, quote_table};
pub use source::{NAME, PgSource};

/// Adds the source and the sink `postgres` to `r`: the one line `akit` has for this crate.
#[must_use]
pub fn register(r: Registry) -> Registry {
    r.source_of(NAME, |s, reg| match s {
        SourceConf::Postgres(c) => Ok(Arc::new(PgSource::new(c, reg)?) as Arc<dyn Source>),
        other => Err(format!("{:?} is not the postgres source", other.name())),
    })
    .sink_of(sink::NAME, |s, reg| match s {
        SinkModule::Postgres(c) => Ok(Arc::new(PgSink::new(c, reg)?) as Arc<dyn Sink>),
        other => Err(format!("{:?} is not the postgres sink", other.name())),
    })
}
