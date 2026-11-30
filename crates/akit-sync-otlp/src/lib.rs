#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's OpenTelemetry logs (I210, fit's I219 and its `sync/otlp`): the sink
//! `otlp_logs`.
//!
//! - [`OtlpLogsSink`]: exports records as OTLP log records over OTLP/HTTP (`/v1/logs`, added
//!   to each URL unless they end in it), protobuf (`application/x-protobuf`) or JSON, gzipped
//!   unless `compression` is `none`, to an OpenTelemetry Collector or any OTLP receiver. A
//!   record's body is the line its codec makes (`line` by default), or its row as a typed map
//!   (`body row`: ints, floats, booleans, bytes, arrays and maps as OTLP has them; a uint past
//!   int64, decimals, times, dates and JSON as text); its time is `timestamp_field`'s or its
//!   commit time, its observed time the export's; its severity `severity_field`'s, text
//!   numbered as OTLP numbers it or a number from 1 to 24; `trace_id_field` and `span_id_field`
//!   tie it to a span. Its attributes and the resource's are templates of its fields
//!   (`akit.namespace` and `akit.op` by default), records whose resources come out the same
//!   exported together under it, with `service.name` (`service_name`, fit's `fit` by default, which the v1 freeze promises) and
//!   `service.version`, under the scope `akit`, as akit's own telemetry has them. `headers_file`
//!   adds a vendor's headers. A batch is exported in order, in requests of up to
//!   `max_request_bytes`; one the receiver refuses (400 or 413) is split in halves until the
//!   record it refuses is found, which fails for good, `on_error` taking it, those before it
//!   exported. A partial success is a warning, since the receiver does not say which records it
//!   dropped.
//!
//! The connection (its URLs in turn, credentials, TLS, retries on 408, 429 and 5xx with
//! `Retry-After`) and the record templates are `akit-sync-loki`'s, which holds what the log sinks
//! share, as fit's `sync/internal` does. Requests go through akio's asynchronous HTTP client on
//! the role's engine (or one of the sink's own), the writer's thread waiting for the answer,
//! never an I/O thread, bounded by `timeout` and its `Ctx`.
//!
//! The connector is added to the sync role's modules by [`register`], which `akit` calls where
//! it builds them (`akit::sync_registry`); its params are read by akit-config
//! (`akit_config::sync::OtlpLogsSink`, `crates/akit-config/src/sync/otlp.rs`).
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

mod sink;

pub use sink::{OtlpLogsSink, SCOPE, VERSION, Warn, partial_success};

/// The module name of the sink.
pub const NAME: &str = "otlp_logs";

/// Adds the sink `otlp_logs` to `r`: the one line `akit` has for this crate.
#[must_use]
pub fn register(r: Registry) -> Registry {
    r.sink_of(NAME, |s, reg| match s {
        SinkModule::OtlpLogs(c) => Ok(Arc::new(OtlpLogsSink::new(c, reg)?) as Arc<dyn Sink>),
        other => Err(format!("{:?} is not the otlp_logs sink", other.name())),
    })
}

#[cfg(test)]
mod tests;
