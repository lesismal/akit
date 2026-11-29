#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! fit's sync role (the Sync track, I170, fit's I163 and its decision 036): pipelines that read
//! records from a source, put them through transforms and write them to sinks, with a checkpoint
//! saved only once every sink has acknowledged what it covers.
//!
//! - [`Record`] and [`Value`]: one record model for every connector, with typed values, and
//!   their canonical JSON ([`json`]), byte for byte fit's.
//! - [`Runtime`]: the pipelines a config's `sync` sets, each on threads of its own (a source, a
//!   dispatcher, one for each sink, one for the checkpoint), never an akio I/O thread; a bounded
//!   queue between the source and the sinks, batches bounded in records, bytes and time,
//!   acknowledgements moving a watermark of contiguous positions never inside a transaction.
//! - The checkpoint file, `<state_dir>/<pipeline>.json`, fit's format, so that a pipeline moves
//!   between fit and akit with it.
//! - The connectors for tests and trials: the source `generate`, the sinks `memory` and
//!   `stdout` ([`testconn`]); other modules come from a [`Registry`].
//! - The built-in transforms (I171, fit's I164): `filter`, `route`, `fields`, `key`, `cast`,
//!   `mask` and `envelope`, chained in order, a record copied once a chain.
//! - WASM plugins for sync (I172, fit's I165): the transform, codec, source and sink `wasm`
//!   ([`wasm`]), on akio-wasm's instance pool, never an I/O thread, records crossing as canonical
//!   JSON or in the binary form ([`binary`]); a [`BatchTransform`] takes the dispatcher's records
//!   at once, and [`Codec`]s turn bytes into records and back.
//! - The built-in codecs `line`, `json` and `csv` (I173, fit's I166), and
//!   [`Registry::codec_of`], which makes the codec a connector's params name.
//! - The connectors of crates of their own (`akit-sync-file` and those after it), each added to
//!   the [`Registry`] by its crate's `register`, which `akit` calls (`akit::sync_registry`).
//! - [`SYNC`]: the role `akit run` runs, and [`role`], the same with a registry of its caller's.
//!
//! Part of [akit](https://github.com/lesismal/akit); see `docs/dev-plan.md` for the iterations that
//! fill this crate in.

pub mod binary;
mod checkpoint;
mod codec;
mod connector;
pub mod json;
mod pipeline;
mod record;
mod role;
mod runtime;
mod stages;
pub mod testconn;
mod transform;
mod value;
pub mod wasm;

pub use checkpoint::{CHECKPOINT_VERSION, Loaded};
pub use codec::{CsvCodec, JsonCodec, LineCodec, parse_plain};
pub use connector::{
    BatchTransform, CODECS, Codec, Ctx, NewCodec, NewSink, NewSinkOf, NewSource, NewSourceOf,
    NewTransform, Registry, Run, SINKS, SOURCES, Sink, Source, Stopped, TRANSFORMS, Transform,
    WriteError,
};
pub use pipeline::{Point, QueueStatus};
pub use record::{Op, Record, Tx};
pub use role::{SYNC, role};
pub use runtime::{CrashHook, DEFAULT_STOP_TIMEOUT, LogFn, Options, Runtime, Status, check};
pub use transform::{append_plain, row_of, text_of};
pub use value::{Date, Field, Kind, Time, Value};

/// Reads the checkpoint file at `path`, as a pipeline does when it starts: its position, and
/// what of fit's it keeps.
///
/// # Errors
///
/// A file that cannot be read, does not parse, or is of a later version.
pub fn read_checkpoint(path: &std::path::Path) -> Result<Loaded, String> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    checkpoint::read(&String::from_utf8_lossy(&data))
}

#[cfg(test)]
mod tests;
