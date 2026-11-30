#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's transform `embed` (I212, fit's I221 and its `sync/embed`): it computes a
//! vector from text fields of each record through an OpenAI-compatible embeddings API
//! (`POST {url}/embeddings`), this config's own `llm.proxy` when given no `url`, so that a
//! pipeline from a database to a vector store (the `qdrant` and `milvus` sinks) needs nothing
//! else.
//!
//! - [`EmbedTransform`]: a [`BatchTransform`](akit_sync::BatchTransform). Of each insert, update
//!   and message whose row has one of `fields`, the fields' texts are joined by `separator` and
//!   the vector the API answers is set in `into` (`embedding`), an array of floats; a record
//!   with none of the fields, a delete, a DDL and a row that is not a map pass as they are. A
//!   batch's texts not cached go in requests of `batch_records` (64), `max_parallel` (4) at once,
//!   each text once; the vectors are cached by a SHA-256 of the model, the dimensions and the
//!   text, within `cache_bytes` (32 MiB), the least used dropped first, so that a replay, or an
//!   update that leaves the text as it was, is not sent again. A request that fails after
//!   `attempts` (3, 408, 429 and 5xx sent again with a backoff) fails its records, which
//!   `on_error` takes; one refused for what it carries (400, 413, 422) is asked again text by
//!   text, so that the text the API refuses fails its record alone; a text longer than
//!   `max_text_bytes` (32 KiB) fails its record rather than be cut.
//! - When `url` is left out, the transform calls `llm.proxy`'s API, as the config writes it
//!   (`akit_config::sync::EmbedProxy`, set when the config is read), on loopback whatever address
//!   it listens on, with its certificate pinned when it serves HTTPS ([`proxy_url`]); a config
//!   with neither is refused when it is read, as fit's `Provision` refuses it.
//!
//! Requests go through akit-sync-loki's [`rest::Conn`](akit_sync_loki::rest::Conn) (fit's
//! `fibrest`) on akio's asynchronous HTTP client, on the role's engine
//! ([`akit_sync::Registry::engine`]) or, when the pipeline runs without one (`akit sync run`), on
//! an engine of the connection's own. The transform runs on the pipeline's dispatcher thread
//! (never an I/O thread), which waits for the answers, a request's `max_parallel - 1` others on
//! scoped threads of the batch's own; each is bounded by `timeout` (30 s), answers by 64 MiB,
//! vectors by 65,536 numbers, and all give up once the pipeline's run stops
//! ([`Transform::bind`](akit_sync::Transform::bind)). The key is read from `api_key_env` when
//! the pipeline loads and sent as `Authorization: Bearer`.
//!
//! The transform is added to the sync role's modules by [`register`], which `akit` calls where
//! it builds them (`akit::sync_registry`); its params are read by akit-config
//! (`akit_config::sync::Embed`, `crates/akit-config/src/sync/embed.rs`).
//!
//! Part of [akit](https://github.com/lesismal/akit); see `docs/dev-plan.md` for the iterations that
//! fill this crate in.

use akit_config::sync::Transform as TransformConf;
use akit_sync::{Registry, Transform};

mod cache;
mod embed;

pub use embed::{EmbedTransform, MAX_RESPONSE_BYTES, proxy_url};

/// The module name of the transform.
pub const NAME: &str = "embed";

/// Adds the transform `embed` to `r`: the one line `akit` has for this crate.
#[must_use]
pub fn register(r: Registry) -> Registry {
    r.transform_of(NAME, |t, reg| match t {
        TransformConf::Embed(c) => Ok(Box::new(EmbedTransform::new(c, reg)?) as Box<dyn Transform>),
        other => Err(format!("{:?} is not the embed transform", other.name())),
    })
}

#[cfg(test)]
mod tests;
