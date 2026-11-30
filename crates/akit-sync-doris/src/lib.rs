#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's Apache Doris and StarRocks (I209, fit's I218 and its `sync/doris`): the sink
//! `doris` and the source `doris`, one module for both systems, `flavor` naming the one loaded
//! into.
//!
//! - [`DorisSink`]: each run of a batch's records for one table is a Stream Load (`PUT
//!   /api/{db}/{table}/_stream_load`) of JSON rows (a row a line on Doris, an array on
//!   StarRocks) or CSV, naming its columns, with a [`label`] made from the run's first and last
//!   records' origins or positions, so that a run loaded again after a crash is refused as
//!   already loaded (`Label Already Exists` of a finished load counts as loaded). Deletes are
//!   the row before (or the key) with Doris's `__DORIS_DELETE_SIGN__` or StarRocks's `__op`
//!   set to 1, sent only in a run that has one; `partial_columns` sends Doris's
//!   `partial_columns` or StarRocks's `partial_update`. A frontend's redirect to a backend is
//!   followed with the credentials, never from https to http. A load refused for its rows is
//!   split in halves until the record it cannot take is found, which fails for good, those
//!   before it loaded. 408, 429, 5xx and failures to answer are sent again, five times in all,
//!   with a backoff.
//! - [`DorisSource`]: a table's or a query's rows read over MySQL's protocol (a frontend's
//!   query port, with akit-sync-mysql's client) by keyset, `(cursor, key) > (last)` spelled
//!   out as `(a > x) OR (a = x AND b > y)`, in pages; then, with a cursor, polled. The
//!   checkpoint is fit's bytes (`{"after":["literal",...]}`), its literals checked when read
//!   back.
//!
//! The sink's requests go through akio's asynchronous HTTP client, on the role's engine
//! ([`akit_sync::Registry::engine`]), or, when the pipeline runs without one (`akit sync run`),
//! on an engine of the sink's own, made at the first request and stopped when the sink is
//! dropped. The writer's thread waits for the answer (never an I/O thread), bounded by
//! `timeout`, and gives up once its `Ctx` is done; an answer is read up to 16 MiB. The source's
//! connection is a blocking one of the pipeline's thread, each wait bounded by `timeout`.
//!
//! The connector is added to the sync role's modules by [`register`], which `akit` calls where
//! it builds them (`akit::sync_registry`); its params are read by akit-config
//! (`akit_config::sync::DorisSink` and `DorisSource`, `crates/akit-config/src/sync/doris.rs`).
//!
//! Part of [akit](https://github.com/lesismal/akit); see `docs/dev-plan.md` for the iterations that
//! fill this crate in.

use std::sync::Arc;

use akit_config::sync::{SinkModule, Source as SourceConf};
use akit_sync::{Registry, Sink, Source};

mod conn;
mod sink;
mod source;
mod values;

pub use conn::{
    ATTEMPTS, Conn, MAX_REDIRECTS, MAX_RESPONSE_BYTES, Request, Response, clip, transient,
};
pub use sink::{
    DORIS_DELETE_SIGN, DorisSink, LoadError, LoadResult, STARROCKS_OP, label, path_escape,
};
pub use source::{Dialer, DorisSource, QueryConn, after, parse_position, position_of};
pub use values::{
    Cell, append_csv, append_json, check_literal, go_float_g, literal, quote, quote_ident,
    quote_name, truthy, wire_value,
};

/// The module name of the sink and the source.
pub const NAME: &str = "doris";

/// Adds the sink and the source `doris` to `r`: the one line `akit` has for this crate.
#[must_use]
pub fn register(r: Registry) -> Registry {
    r.sink_of(NAME, |s, reg| match s {
        SinkModule::Doris(c) => Ok(Arc::new(DorisSink::new(c, reg)?) as Arc<dyn Sink>),
        other => Err(format!("{:?} is not the doris sink", other.name())),
    })
    .source_of(NAME, |s, reg| match s {
        SourceConf::Doris(c) => Ok(Arc::new(DorisSource::new(c, reg)?) as Arc<dyn Source>),
        other => Err(format!("{:?} is not the doris source", other.name())),
    })
}

#[cfg(test)]
mod tests;
