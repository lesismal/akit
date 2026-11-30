#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's TiDB (I192b, fit's I185: `sync/tidb`): the source `tidb`. It reads a snapshot
//! of `tables` over MySQL's protocol, all at one TiDB timestamp (`tidb_snapshot`), in pages by
//! primary key, then the changes a TiCDC changefeed writes to Kafka in canal-json or TiCDC's
//! simple protocol, read by the `kafka` source from offsets in the checkpoint, those committed at
//! or before the snapshot's timestamp left out. TiDB as a sink is the `mysql` sink.
//!
//! A crate of its own, as fit's `sync/tidb` is a package of its own, so that neither
//! `akit-sync-kafka` nor `akit-sync-mysql` depends on the other: this one depends on both (the
//! kafka source, the MySQL client), and on akit-sync's change codecs. Everything runs on the
//! pipeline's source thread, never an I/O thread: the MySQL client blocks there within its
//! timeout, the kafka source as it does alone.

use std::sync::Arc;

use akit_config::sync::Source as SourceConf;
use akit_sync::Registry;

mod snapshot;
pub mod source;

pub use source::TidbSource;

#[cfg(test)]
mod tests;

/// The module's name.
pub const NAME: &str = "tidb";

/// Adds the source `tidb` to `r`.
#[must_use]
pub fn register(r: Registry) -> Registry {
    r.source_of(NAME, |s, reg| match s {
        SourceConf::Tidb(c) => {
            let src: Arc<dyn akit_sync::Source> = Arc::new(TidbSource::new(c, reg)?);
            Ok(src)
        }
        other => Err(format!("{:?} is not the tidb source", other.name())),
    })
}
