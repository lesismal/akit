#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's SQL Server (fit's `sync/mssql`): [`wire`], a TDS client (I206); [`source`],
//! the source `mssql`, CDC's change tables or change tracking after a snapshot without locks
//! (I207); [`sink`], the sink `mssql`, `MERGE` upserts, deletes and bulk loads (I208); [`conn`],
//! the connection params they share. [`register`] adds the source and the sink to a registry.

use std::sync::Arc;

use akit_config::sync::{SinkModule, Source as SourceConf};
use akit_sync::{Registry, Sink, Source};

mod cdc;
pub mod conn;
mod ct;
pub mod sink;
mod snapshot;
pub mod source;
pub mod values;
pub mod wire;

#[cfg(test)]
mod auth_tests;
#[cfg(test)]
mod http_fake;
#[cfg(test)]
mod sink_fake;
#[cfg(test)]
mod sink_tests;
#[cfg(test)]
mod source_fake;
#[cfg(test)]
mod source_tests;

pub use sink::MssqlSink;
pub use source::MssqlSource;

/// The source's messages, in akit's sync logger.
fn log(level: source::LogLevel, msg: &str) {
    match level {
        source::LogLevel::Info => akit_observe::info!(Sync, "sync mssql: {msg}"),
        source::LogLevel::Warn => akit_observe::warn!(Sync, "sync mssql: {msg}"),
    }
}

/// The modules' name.
pub const NAME: &str = "mssql";

/// Adds the source and the sink `mssql` to `r`.
#[must_use]
pub fn register(r: Registry) -> Registry {
    r.source_of(NAME, |s, reg| match s {
        SourceConf::Mssql(c) => {
            let s = MssqlSource::new(reg, c)?.with_log(Arc::new(log));
            Ok(Arc::new(s) as Arc<dyn Source>)
        }
        other => Err(format!("{:?} is not the mssql source", other.name())),
    })
    .sink_of(NAME, |s, reg| match s {
        SinkModule::Mssql(c) => Ok(Arc::new(MssqlSink::new(reg, c)?) as Arc<dyn Sink>),
        other => Err(format!("{:?} is not the mssql sink", other.name())),
    })
}
