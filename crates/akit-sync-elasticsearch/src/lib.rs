#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's Elasticsearch and OpenSearch (I175 and I176, fit's I168 and I169 and its
//! `sync/elasticsearch`): the sink `elasticsearch`, which writes records with the `_bulk` API, the
//! source `elasticsearch`, which reads an index pattern's documents, and the connection ([`Conn`])
//! they share.
//!
//! - [`ElasticsearchSink`]: inserts and updates as `index` (or `create`) of the row as a plain
//!   JSON document, deletes as `delete`, each by an `_id` made from the record's key
//!   ([`doc_id`]), into the index the namespace or a template with the commit time's date names;
//!   `routing` and `pipeline`; bulks of at most `max_request_bytes`. Items the cluster refuses
//!   for being busy (429) or failing (5xx) are sent again alone with a backoff, with the later
//!   writes of the same documents, a 429 for as long as it lasts; an item refused for good (a
//!   mapping error) fails its record permanently, which `on_error` takes at once.
//! - [`ElasticsearchSource`]: a snapshot through a point in time and `search_after` (on
//!   `_shard_doc`, or `_id` in OpenSearch), then, when `cursor` names a field, polling by it with
//!   the `_id`s read at its last value left out; the checkpoint is fit's bytes. In a job without a
//!   cursor it is a [`akit_sync::Chunker`]: slices of the `_id`, each read through a scroll of its
//!   own. Pages adapt to `max_page_bytes`; points in time and scrolls are closed when they end.
//! - [`Conn`]: the cluster's URLs in turn (failover on a connection's error, a timeout, a 502,
//!   503 or 504), basic authentication or an API key from the environment, TLS with a CA of its
//!   own, a client certificate and a server name; what the cluster is ([`Info`]), asked at the
//!   first write: Elasticsearch 7 and 8 and OpenSearch 1 and 2 take the same `_bulk`, and
//!   OpenSearch is refused an API key.
//!
//! Requests go through akio's asynchronous HTTP client, on the role's engine
//! ([`akit_sync::Registry::engine`]), or, when the pipeline runs without one (`akit sync run`),
//! on an engine of the connection's own, made at the first request and stopped when the sink or
//! the source is dropped. The writer's or the reader's thread waits for the answer (never an I/O
//! thread: the pipeline's sources, chunk readers and writers are threads of their own), and gives
//! up once its `Ctx` is done.
//!
//! The connector is added to the sync role's modules by [`register`], which `akit` calls where
//! it builds them (`akit::sync_registry`); its params are read by akit-config
//! (`akit_config::sync::ElasticsearchSink` and `ElasticsearchSource`,
//! `crates/akit-config/src/sync/elasticsearch.rs`).
//!
//! Part of [akit](https://github.com/lesismal/akit); see `docs/dev-plan.md` for the iterations that
//! fill this crate in.

use std::sync::Arc;

use akit_config::sync::{SinkModule, Source as SourceConf};
use akit_sync::{Registry, Sink, Source};

mod conn;
mod sink;
mod source;

pub use conn::{Conn, ConnParams, DEFAULT_MAX_RESPONSE_BYTES, Info, Response};
pub use sink::{ElasticsearchSink, ITEM_ATTEMPTS, MAX_ID_BYTES, doc_id};
pub use source::{ElasticsearchSource, MAX_EQUAL_IDS, PIT_GONE};

/// The module name of the sink and the source.
pub const NAME: &str = "elasticsearch";

/// Adds the sink and the source `elasticsearch` to `r`: the one line `akit` has for this crate.
#[must_use]
pub fn register(r: Registry) -> Registry {
    r.sink_of(NAME, |s, reg| match s {
        SinkModule::Elasticsearch(c) => {
            Ok(Arc::new(ElasticsearchSink::new(c, reg)?) as Arc<dyn Sink>)
        }
        other => Err(format!("{:?} is not the elasticsearch sink", other.name())),
    })
    .source_of(NAME, |s, reg| match s {
        SourceConf::Elasticsearch(c) => {
            Ok(Arc::new(ElasticsearchSource::new(c, reg)?) as Arc<dyn Source>)
        }
        other => Err(format!(
            "{:?} is not the elasticsearch source",
            other.name()
        )),
    })
}

#[cfg(test)]
mod tests;
