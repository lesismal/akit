#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's Qdrant (I212, fit's I221 and its `sync/qdrant`): the sink `qdrant`, and what
//! the vector database sinks share, as fit's `sync/internal/vecutil` holds it for them (the
//! `milvus` sink of `akit-sync-milvus` builds on it).
//!
//! - [`QdrantSink`]: writes records to Qdrant collections over its REST API. Inserts and
//!   updates upsert a point (`PUT /collections/<c>/points?wait=true`) of the row's vector field
//!   (`vector_field`, `embedding` by default: an array of numbers, or JSON of one, as fit's
//!   `embed` transform makes; `vector_name` for a collection of named vectors) and the rest of
//!   the row (or `payload`'s fields) as its payload; deletes delete it
//!   (`POST .../points/delete?wait=true`). The point's ID comes from the record's key ([`point_id`]):
//!   an unsigned integer or a UUID as they are, any other key a UUID made from its text, the same
//!   each time. The collection (`collection`, a template of `{namespace}` and fields) must exist:
//!   its size, distance and index are choices a record cannot make. A batch's records of one ID
//!   are written as its last, deletes and upserts in requests of their own, up to
//!   `max_request_bytes`, since Qdrant does not order two writes of one ID in a request; a 408,
//!   429 or 5xx is tried again with a backoff; a point Qdrant refuses (400, 413 or 422: a vector
//!   of the wrong size) is found by writing the batch again record by record, and fails for good,
//!   `on_error` taking it, those before it written.
//! - [`vecutil`] (fit's `sync/internal/vecutil`, with the parts of `fibrest` and `tmpl` the
//!   vector sinks use): a batch cut to each key's last record, a key's text, a collection's
//!   name, the connection, secrets, and the batch written again to find the record refused.
//!
//! Requests go through akit-sync-loki's [`rest::Conn`](akit_sync_loki::rest::Conn) (fit's
//! `fibrest`) on akio's asynchronous HTTP client, on the role's engine
//! ([`akit_sync::Registry::engine`]) or, when the pipeline runs without one (`akit sync run`), on
//! an engine of the connection's own. The writer's thread waits for the answer (never an I/O
//! thread), bounded by `timeout` (30 s), and gives up once its `Ctx` is done, between tries
//! too. TLS takes a CA of its own, a client certificate and a server name; the API key is read
//! from `api_key_env` when the pipeline loads and sent as the `api-key` header.
//!
//! The connector is added to the sync role's modules by [`register`], which `akit` calls where
//! it builds them (`akit::sync_registry`); its params are read by akit-config
//! (`akit_config::sync::QdrantSink`, `crates/akit-config/src/sync/qdrant.rs`).
//!
//! Part of [akit](https://github.com/lesismal/akit); see `docs/dev-plan.md` for the iterations that
//! fill this crate in.

use std::sync::Arc;

use akit_config::sync::SinkModule;
use akit_sync::{Registry, Sink};

/// A record of the fields given, the others their defaults: the tests', since a record's
/// pipeline fields are akit-sync's own.
#[cfg(test)]
macro_rules! record {
    ($($f:ident: $v:expr),* $(,)?) => {{
        let mut r = akit_sync::Record::default();
        $(r.$f = $v;)*
        r
    }};
}

mod sink;
pub mod vecutil;

pub use sink::{QdrantSink, path_escape, point_id, vector};

/// The module name of the sink.
pub const NAME: &str = "qdrant";

/// Adds the sink `qdrant` to `r`: the one line `akit` has for this crate.
#[must_use]
pub fn register(r: Registry) -> Registry {
    r.sink_of(NAME, |s, reg| match s {
        SinkModule::Qdrant(c) => Ok(Arc::new(QdrantSink::new(c, reg)?) as Arc<dyn Sink>),
        other => Err(format!("{:?} is not the qdrant sink", other.name())),
    })
}

#[cfg(test)]
mod tests;
