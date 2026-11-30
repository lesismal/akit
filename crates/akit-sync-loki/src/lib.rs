#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's Grafana Loki (I210, fit's I219 and its `sync/loki`): the sink `loki`, and
//! what the log sinks share, as fit's `sync/internal` packages hold it for them (the
//! `otlp_logs` sink of `akit-sync-otlp` builds on it).
//!
//! - [`LokiSink`]: pushes records as log lines to Loki's push API (`/loki/api/v1/push`), as
//!   logproto's `PushRequest` compressed with snappy (Promtail's and Alloy's way) or as Loki's
//!   JSON. A record's line is what its codec makes (`line` by default); its time is
//!   `timestamp_field`'s, its commit time, or the write's, a nanosecond apart in a batch; its
//!   stream's labels are the `labels` templates of its configured fields only, so a source
//!   cannot raise the streams' cardinality, and a label whose value comes out empty is left out;
//!   structured metadata (Loki 3) the same way. A batch is pushed in order, a request for each
//!   run of one tenant (`tenant`, or `tenant_field`'s value, sent as `X-Scope-OrgID`) up to
//!   `max_request_bytes`, each stream's entries sorted by time in it. A push Loki refuses (400 or
//!   413) is split in halves until the entry it refuses is found, which fails for good,
//!   `on_error` taking it, those before it pushed: Loki keeps one copy of an entry pushed again
//!   with the same stream, time and line.
//! - [`rest::Conn`] (fit's `fibrest`): the server's URLs, the one that answered last first and
//!   the next in turn while one fails to answer (a connection's error, a timeout, 502, 503 or
//!   504); basic or bearer credentials from the environment; TLS with a CA of its own, a client
//!   certificate and a server name; a request sent again on a connection's error, 408, 429 and
//!   5xx, five times in all, waiting 200 ms doubling to 30 s or what `Retry-After` asks, then
//!   the pipeline's own retry.
//! - [`tmpl`]: the record templates the labels and attributes are made of (`{field}`,
//!   `{$namespace}`, `{$op}`, `{$source}`, `{$key}`, `{$commit_time}`) and the time a field
//!   holds; [`pb`]: protocol buffers appended by hand.
//!
//! Requests go through akio's asynchronous HTTP client, on the role's engine
//! ([`akit_sync::Registry::engine`]), or, when the pipeline runs without one (`akit sync run`),
//! on an engine of the connection's own, made at the first request and stopped when the sink is
//! dropped. The writer's thread waits for the answer (never an I/O thread), bounded by
//! `timeout`, and gives up once its `Ctx` is done, between tries too; an answer is read up to
//! 16 MiB.
//!
//! The connector is added to the sync role's modules by [`register`], which `akit` calls where
//! it builds them (`akit::sync_registry`); its params are read by akit-config
//! (`akit_config::sync::LokiSink`, `crates/akit-config/src/sync/loki.rs`).
//!
//! Part of [akit](https://github.com/lesismal/akit); see `docs/dev-plan.md` for the iterations that
//! fill this crate in.

use std::sync::Arc;

use akit_config::sync::SinkModule;
use akit_sync::{Registry, Sink};

/// A record of the fields given, the others their defaults: the tests', since a record's
/// pipeline fields are akit-sync's own.
#[cfg(test)]
macro_rules! rec {
    ($($f:ident: $v:expr),* $(,)?) => {{
        let mut r = akit_sync::Record::default();
        $(r.$f = $v;)*
        r
    }};
}

pub mod pb;
pub mod rest;
mod sink;
pub mod tmpl;

pub use sink::{LokiSink, PUSH_PATH, TEST_STREAM, escape};

/// The module name of the sink.
pub const NAME: &str = "loki";

/// Adds the sink `loki` to `r`: the one line `akit` has for this crate.
#[must_use]
pub fn register(r: Registry) -> Registry {
    r.sink_of(NAME, |s, reg| match s {
        SinkModule::Loki(c) => Ok(Arc::new(LokiSink::new(c, reg)?) as Arc<dyn Sink>),
        other => Err(format!("{:?} is not the loki sink", other.name())),
    })
}

#[cfg(test)]
mod tests;
