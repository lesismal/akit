#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's Milvus (I212, fit's I221 and its `sync/milvus`): the sink `milvus`.
//!
//! - [`MilvusSink`]: writes records to Milvus (2.4 and later, Zilliz Cloud too) collections over
//!   its RESTful API v2. Inserts and updates upsert the row as an entity
//!   (`/v2/vectordb/entities/upsert`), its primary key (`primary_key`, `id` by default) set from
//!   the record's key ([`primary_key`]: an `Int64` from a single integer, a `VarChar` of any other
//!   key's text), the row's fields (or `fields`') beside it, its vectors arrays of numbers;
//!   deletes delete by the key (`/v2/vectordb/entities/delete`, `pk in [...]`), written as the
//!   collection's primary key's type, which the sink reads by describing the collection at its
//!   first delete (Milvus converts an upsert's key, but refuses a filter's of the other type). The
//!   collection (`collection`, a template of `{namespace}` and fields, in `database`) must exist,
//!   its primary key not `auto_id`. A batch's records of one key are written as its last, deletes
//!   and upserts in requests of their own, up to `max_request_bytes`; a 408, 429, 5xx or a Milvus
//!   error of a busy server (codes 1 to 9: not ready, rate and quota limits) is tried again with
//!   a backoff; an entity Milvus refuses (400, 413, code 1100 or 1800 to 1899: a vector of the
//!   wrong size, a field the schema lacks) is found by writing the batch again record by record,
//!   and fails for good, `on_error` taking it, those before it written.
//!
//! The connection is akit-sync-loki's [`rest::Conn`](akit_sync_loki::rest::Conn) (fit's
//! `fibrest`), on akio's asynchronous HTTP client, and what the vector sinks share is
//! akit-sync-qdrant's [`vecutil`](akit_sync_qdrant::vecutil). The writer's thread waits for the
//! answer (never an I/O thread), bounded by `timeout` (30 s), and gives up once its `Ctx` is
//! done, between tries too. TLS takes a CA of its own, a client certificate and a server name;
//! the credentials are a token (`token_env`: an API key, or `user:password`) or `username` and
//! `password_env`, sent as `Authorization: Bearer`, read when the pipeline loads.
//!
//! The connector is added to the sync role's modules by [`register`], which `akit` calls where
//! it builds them (`akit::sync_registry`); its params are read by akit-config
//! (`akit_config::sync::MilvusSink`, `crates/akit-config/src/sync/milvus.rs`).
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

pub use sink::{MAX_DESCRIBED, MilvusSink, busy, literal_for, primary_key, refused};

/// The module name of the sink.
pub const NAME: &str = "milvus";

/// Adds the sink `milvus` to `r`: the one line `akit` has for this crate.
#[must_use]
pub fn register(r: Registry) -> Registry {
    r.sink_of(NAME, |s, reg| match s {
        SinkModule::Milvus(c) => Ok(Arc::new(MilvusSink::new(c, reg)?) as Arc<dyn Sink>),
        other => Err(format!("{:?} is not the milvus sink", other.name())),
    })
}

#[cfg(test)]
mod tests;
