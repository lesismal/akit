#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's ClickHouse (I177, fit's I170 and its `sync/clickhouse`): the sink
//! `clickhouse`, the source `clickhouse`, and the connection ([`Conn`]) they share, over
//! ClickHouse's HTTP interface.
//!
//! - [`ClickHouseSink`]: each run of a batch's records for one table is an `INSERT` of
//!   `JSONEachRow` rows with an `insert_deduplication_token` made from the run's first and last
//!   positions ([`dedup_token`]), so a batch written again after a crash is dropped by the
//!   server. Inserts and updates are the row with a version column (the commit time in Unix
//!   nanoseconds, 0 without one, or `version_field`'s value); a delete is a row of the key (or the
//!   row as it was) with the version and a deleted flag set to 1, so that a
//!   `ReplacingMergeTree(_version, _deleted)` read with `FINAL` holds each key's last state.
//!   `deletes: "delete"` writes them as lightweight `DELETE`s, and then sends the inserts
//!   without deduplication. A row the server cannot parse fails its record for good, the rows
//!   before it written.
//! - [`ClickHouseSource`]: a table's or a query's rows read by keyset, `(cursor, key) > (last)`
//!   in pages, the bounds as query parameters of the columns' own types and their values as
//!   `toString` writes them; then, with a cursor, polling for rows past it. The checkpoint is
//!   fit's bytes (`{"after":[{"t":...,"v":...}]}`). In a job with `chunk_rows` it is a
//!   [`akit_sync::Chunker`]: ranges of the key.
//! - [`Conn`]: the server's URLs in turn (failover on a connection's error, a timeout, a 502,
//!   503 or 504), basic authentication with a password from the environment, TLS with a CA of
//!   its own, a client certificate and a server name, `database`; ClickHouse's error code read
//!   from `X-ClickHouse-Exception-Code` ([`ServerError`]).
//!
//! Requests go through akio's asynchronous HTTP client, on the role's engine
//! ([`akit_sync::Registry::engine`]), or, when the pipeline runs without one (`akit sync run`),
//! on an engine of the connection's own, made at the first request and stopped when the sink or
//! the source is dropped. The writer's or the reader's thread waits for the answer (never an I/O
//! thread), bounded by `timeout`, and gives up once its `Ctx` is done; an answer is read whole,
//! 64 MiB at most.
//!
//! The connector is added to the sync role's modules by [`register`], which `akit` calls where
//! it builds them (`akit::sync_registry`); its params are read by akit-config
//! (`akit_config::sync::ClickHouseSink` and `ClickHouseSource`,
//! `crates/akit-config/src/sync/clickhouse.rs`).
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
    Conn, DEFAULT_MAX_RESPONSE_BYTES, Error, Query, ServerError, encode_query, quote_name,
};
pub use sink::{ClickHouseSink, MAX_DELETE_QUERY, dedup_token, literal};
pub use source::{Bound, ClickHouseSource, position_of};
pub use values::{escape_param, to_value, unwrap};

/// The module name of the sink and the source.
pub const NAME: &str = "clickhouse";

/// Adds the sink and the source `clickhouse` to `r`: the one line `akit` has for this crate.
#[must_use]
pub fn register(r: Registry) -> Registry {
    r.sink_of(NAME, |s, reg| match s {
        SinkModule::ClickHouse(c) => Ok(Arc::new(ClickHouseSink::new(c, reg)?) as Arc<dyn Sink>),
        other => Err(format!("{:?} is not the clickhouse sink", other.name())),
    })
    .source_of(NAME, |s, reg| match s {
        SourceConf::ClickHouse(c) => {
            Ok(Arc::new(ClickHouseSource::new(c, reg)?) as Arc<dyn Source>)
        }
        other => Err(format!("{:?} is not the clickhouse source", other.name())),
    })
}

#[cfg(test)]
mod tests;
