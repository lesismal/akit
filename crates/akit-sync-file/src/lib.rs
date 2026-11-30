#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's files (I173, fit's I166 and its `sync/file`): the source `file`, which tails
//! files as Filebeat does, following rotation by rename and by copy and truncation, and the sink
//! `file`, which writes records as lines through akit's log file sink, rotated and kept as the
//! logs are.
//!
//! - [`FileSource`]: the paths' globs scanned each `scan_interval`; each file known by its device,
//!   inode and a fingerprint of its head, so a renamed file is followed, a reused inode is a new
//!   file, a truncated file is read again from its start, a copy taken before a truncation is read
//!   on from where its original was, and a file deleted while read is finished first. Lines up to
//!   `max_line_bytes`, a partial last line held until it ends or `close_after` passes, multiline
//!   events, at most `max_open_files` open; the checkpoint is every file's device, inode,
//!   fingerprint and offset, byte for byte fit's.
//! - [`FileSink`]: records written as lines, by a codec or a template, through the process's log
//!   files ([`akit_observe::Files::process`]), a batch acknowledged once written and synced.
//!
//! Both run on the pipeline's own threads, never an akio I/O thread: their reads, scans, writes
//! and syncs block there.
//!
//! The connector is added to the sync role's modules by [`register`], which `akit` calls where it
//! builds them (`akit::sync_registry`); its params are read by akit-config
//! (`akit_config::sync::FileSource` and `FileSink`, `crates/akit-config/src/sync/file.rs`).
//!
//! Part of [akit](https://github.com/lesismal/akit); see `docs/dev-plan.md` for the iterations that
//! fill this crate in.

use std::sync::Arc;

use akit_config::sync::{SinkModule, Source as SourceConf};
use akit_sync::{Registry, Sink, Source};

mod conntest;
mod glob;
mod sink;
mod source;

pub use glob::glob;
pub use sink::FileSink;
pub use source::{Clock, FileSource};

/// The module name of the source and of the sink.
pub const NAME: &str = "file";

/// Adds the source and the sink `file` to `r`: the one line `akit` has for this crate.
#[must_use]
pub fn register(r: Registry) -> Registry {
    r.source_of(NAME, |s, reg| match s {
        SourceConf::File(c) => Ok(Arc::new(FileSource::new(c, reg)?) as Arc<dyn Source>),
        other => Err(format!("{:?} is not the file source", other.name())),
    })
    .sink_of(NAME, |s, reg| match s {
        SinkModule::File(c) => Ok(Arc::new(FileSink::new(c, reg)?) as Arc<dyn Sink>),
        other => Err(format!("{:?} is not the file sink", other.name())),
    })
}

#[cfg(test)]
mod tests;
