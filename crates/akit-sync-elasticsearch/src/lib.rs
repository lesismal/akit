#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's Elasticsearch and OpenSearch (I175, fit's I168 and its `sync/elasticsearch`):
//! the sink `elasticsearch`, which writes records with the `_bulk` API, and the connection
//! ([`Conn`]) it will share with the source (I176).
//!
//! - [`ElasticsearchSink`]: inserts and updates as `index` (or `create`) of the row as a plain
//!   JSON document, deletes as `delete`, each by an `_id` made from the record's key
//!   ([`doc_id`]), into the index the namespace or a template with the commit time's date names;
//!   `routing` and `pipeline`; bulks of at most `max_request_bytes`. Items the cluster refuses
//!   for being busy (429) or failing (5xx) are sent again alone with a backoff, with the later
//!   writes of the same documents, a 429 for as long as it lasts; an item refused for good (a
//!   mapping error) fails its record permanently, which `on_error` takes at once.
//! - [`Conn`]: the cluster's URLs in turn (failover on a connection's error, a timeout, a 502,
//!   503 or 504), basic authentication or an API key from the environment, TLS with a CA of its
//!   own, a client certificate and a server name; what the cluster is ([`Info`]), asked at the
//!   first write: Elasticsearch 7 and 8 and OpenSearch 1 and 2 take the same `_bulk`, and
//!   OpenSearch is refused an API key.
//!
//! Requests go through akio's asynchronous HTTP client, on the role's engine
//! ([`akit_sync::Registry::engine`]), or, when the pipeline runs without one (`akit sync run`),
//! on an engine of the sink's own, made at the first write and stopped when the sink is dropped.
//! The sink's thread waits for the answer (never an I/O thread: the pipeline's writers are
//! threads of their own), and gives up once its `Ctx` is done.
//!
//! The connector is added to the sync role's modules by [`register`], which `akit` calls where
//! it builds them (`akit::sync_registry`); its params are read by akit-config
//! (`akit_config::sync::ElasticsearchSink`, `crates/akit-config/src/sync/elasticsearch.rs`).
//!
//! Part of [akit](https://github.com/lesismal/akit); see `docs/dev-plan.md` for the iterations that
//! fill this crate in.

use std::sync::Arc;

use akit_config::sync::SinkModule;
use akit_sync::{Registry, Sink};

mod conn;
mod sink;

pub use conn::{Conn, ConnParams, DEFAULT_MAX_RESPONSE_BYTES, Info, Response};
pub use sink::{ElasticsearchSink, ITEM_ATTEMPTS, MAX_ID_BYTES, doc_id};

/// The module name of the sink.
pub const NAME: &str = "elasticsearch";

/// Adds the sink `elasticsearch` to `r`: the one line `akit` has for this crate.
#[must_use]
pub fn register(r: Registry) -> Registry {
    r.sink_of(NAME, |s, reg| match s {
        SinkModule::Elasticsearch(c) => {
            Ok(Arc::new(ElasticsearchSink::new(c, reg)?) as Arc<dyn Sink>)
        }
        other => Err(format!("{:?} is not the elasticsearch sink", other.name())),
    })
}

#[cfg(test)]
mod tests;
