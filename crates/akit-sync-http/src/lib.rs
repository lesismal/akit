#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's HTTP (I178, fit's I171 and its `sync/httpsync` and `handler/syncingest`):
//! the source `http`, the sink `http`, and the handler `sync_ingest` that feeds the source.
//!
//! - [`HttpSource`]: takes the bodies a route's `sync_ingest` handler offers it (JSON, NDJSON,
//!   or a codec's format), reads each into records on the pipeline's source thread, the last
//!   carrying the position `{"run": ..., "request": n}`, and answers the request 200 once every
//!   sink has acknowledged its records ([`akit_sync::Source::acknowledged`]); 400 for a body it
//!   cannot read, 503 when the pipeline stops or restarts first. It is found by its pipeline's
//!   name ([`slot`], [`lookup`]); its pending requests and bytes are bounded, and a body past
//!   them is refused at once. It has no checkpoint to resume from: what was not answered 200
//!   is the client's to send again.
//! - [`HttpSink`]: posts batches as NDJSON or a JSON array (or a codec's format) to one URL,
//!   in requests of at most `max_request_bytes`, with the config's headers, basic or bearer
//!   authentication, TLS, and an idempotency key ([`idempotency_key`]) the same each time a
//!   request is sent again. A 5xx, 408, 429, a timeout or a connection's error is retried by
//!   the pipeline; any other answer but a 2xx fails the records for good.
//! - [`Ingest`], the handler `sync_ingest` ([`MODULES`]): reads the body on the I/O thread into
//!   a buffer bounded by `max_body_bytes` (413 past it), offers it to the source without
//!   waiting, and detaches the request under a deadline: answered from the pipeline's thread,
//!   or 503 with `Retry-After` once `timeout` passes, when the source is busy, or while the
//!   pipeline does not run. The route's middleware applies as to any handler.
//!
//! The sink's requests go through akio's asynchronous HTTP client, on the role's engine
//! ([`akit_sync::Registry::engine`]), or, when the pipeline runs without one (`akit sync
//! run`), on an engine of the sink's own, made at the first request and stopped when the sink
//! is dropped. The writer's thread waits for the answer (never an I/O thread), bounded by
//! `timeout`, and gives up once its `Ctx` is done; an answer is read up to 1 MiB.
//!
//! The connectors are added to the sync role's modules by [`register`], which `akit` calls where
//! it builds them (`akit::sync_registry`); the handler is in [`MODULES`], which akit's
//! `STANDARD` lists. Their params are read by akit-config (`akit_config::sync::HttpSource`,
//! `HttpSink` and `SyncIngest`, `crates/akit-config/src/sync/http.rs`).
//!
//! Part of [akit](https://github.com/lesismal/akit); see `docs/dev-plan.md` for the iterations that
//! fill this crate in.

use std::sync::Arc;

use akit_config::sync::{SinkModule, Source as SourceConf};
use akit_runtime::{HandlerParams, Info};
use akit_sync::{Registry, Sink, Source};

mod ingest;
mod sink;
mod source;

pub use ingest::Ingest;
pub use sink::{HttpSink, MAX_RESPONSE_BYTES, idempotency_key};
pub use source::{Answer, HttpSource, Intake, Outcome, Refused, Slot, json_type, lookup, slot};

/// The module name of the sink and the source.
pub const NAME: &str = "http";

/// Adds the sink and the source `http` to `r`: the one line `akit` has for this crate.
#[must_use]
pub fn register(r: Registry) -> Registry {
    r.sink_of(NAME, |s, reg| match s {
        SinkModule::Http(c) => Ok(Arc::new(HttpSink::new(c, reg)?) as Arc<dyn Sink>),
        other => Err(format!("{:?} is not the http sink", other.name())),
    })
    .source_of(NAME, |s, reg| match s {
        SourceConf::Http(c) => Ok(Arc::new(HttpSource::new(c, reg)?) as Arc<dyn Source>),
        other => Err(format!("{:?} is not the http source", other.name())),
    })
}

/// The handler modules of this crate, for [`akit_runtime::Registry::new`]: `sync_ingest`.
pub static MODULES: &[Info<HandlerParams>] = &[Info::handler(
    "http.handlers.sync_ingest",
    "Hands the bodies POSTed to the route to the http source of the sync pipeline it names, and answers each 200 once every sink of the pipeline has acknowledged its records; 503 with Retry-After when the pipeline is not running, its pending requests are full, or the wait passes timeout, so that a client that sends again until answered 200 loses nothing. The route's middleware, authentication and limits, applies as to any handler.",
    ingest::new,
)];

#[cfg(test)]
mod tests;
