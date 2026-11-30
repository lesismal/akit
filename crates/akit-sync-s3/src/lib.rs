#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's S3 and its compatibles (I194, fit's I187 and its `sync/s3`): the sink `s3`,
//! the source `s3`, the connection ([`Conn`]) they share and the AWS Signature Version 4
//! [`Signer`], which is akit's own (fit's decision: nothing in fit or fib spoke S3).
//!
//! - [`S3Sink`]: each batch put as objects of lines (by a codec: `line`, `json`, `csv` or a
//!   plugin's), several in order past `max_object_bytes` or at each change of namespace when the
//!   key names it, gzipped when `gzip` says, each put whole so it is seen only once complete.
//!   An object is named by the `key` template from its first record's commit time and a hash of
//!   its origin or position ([`position_token`]), so a batch written again after a crash, cut
//!   the same way, is the same object with the same bytes, written over. Nothing is kept across
//!   batches: objects roll by the sink's `batch` limits.
//! - [`S3Source`]: the objects under `prefix` listed in key order (`ListObjectsV2`, pages of
//!   1,000, from the last key), each read as lines in ranges of `range_bytes` with `If-Match` on
//!   its `ETag`, gunzipped when its key ends in `.gz` (`decompress`); then, in a stream, listed
//!   again every `poll_interval`. Its position, fit's bytes, is the object's key and the offset
//!   past the line (`{"key":...,"offset":...}`, `"end":true` at the object's end), so a restart
//!   resumes inside an object ([`Position`]).
//! - [`Conn`]: the endpoint (AWS's of `region` by default), path-style or virtual-hosted
//!   addressing, credentials from `access_key_id` and the environment, a session token, TLS with
//!   a CA of its own and a server name; S3's errors ([`S3Error`]).
//!
//! Requests go through akio's asynchronous HTTP client, on the role's engine
//! ([`akit_sync::Registry::engine`]), or, when the pipeline runs without one (`akit sync run`),
//! on an engine of the connection's own, made at the first request and stopped when the sink or
//! the source is dropped. The writer's or the reader's thread waits for the answer (never an I/O
//! thread), bounded by `timeout`, and gives up once its `Ctx` is done; an answer is read whole,
//! 80 MiB at most, and a body past 1 MiB is written to the connection in pieces as it drains.
//!
//! The connector is added to the sync role's modules by [`register`], which `akit` calls where
//! it builds them (`akit::sync_registry`); its params are read by akit-config
//! (`akit_config::sync::S3Sink` and `S3Source`, `crates/akit-config/src/sync/s3.rs`).
//!
//! Part of [akit](https://github.com/lesismal/akit); see `docs/dev-plan.md` for the iterations that
//! fill this crate in.

use std::sync::Arc;

use akit_config::sync::{SinkModule, Source as SourceConf};
use akit_sync::{Registry, Sink, Source};

mod conn;
mod sigv4;
mod sink;
mod source;
mod times;
mod xml;

pub use conn::{Conn, Error, MAX_RESPONSE_BYTES, Object, Part, S3Error};
pub use sigv4::{
    EMPTY_SHA256, Headers, Signer, Target, amz_date, canonical_query, encode_query, escape, header,
    payload_hash, set_header,
};
pub use sink::{MAX_KEY_BYTES, S3Sink, position_token};
pub use source::{LIST_PAGE, Position, S3Source};
pub use times::{http_date, parse_http_date, parse_rfc3339};

/// The module name of the sink and the source.
pub const NAME: &str = "s3";

/// Adds the sink and the source `s3` to `r`: the one line `akit` has for this crate.
#[must_use]
pub fn register(r: Registry) -> Registry {
    r.sink_of(NAME, |s, reg| match s {
        SinkModule::S3(c) => Ok(Arc::new(S3Sink::new(c, reg)?) as Arc<dyn Sink>),
        other => Err(format!("{:?} is not the s3 sink", other.name())),
    })
    .source_of(NAME, |s, reg| match s {
        SourceConf::S3(c) => Ok(Arc::new(S3Source::new(c, reg)?) as Arc<dyn Source>),
        other => Err(format!("{:?} is not the s3 source", other.name())),
    })
}

#[cfg(test)]
mod tests;
