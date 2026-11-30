#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's MySQL and MariaDB (fit's `sync/mysql`).
//!
//! - [`wire`]: a client of their protocol (fit's `sync/mysql/wire`, I179): a connection's
//!   handshake, TLS, the password plugins, text queries and their result sets, prepared
//!   statements with the binary protocol, multi-row inserts, transactions and the replica's
//!   commands.
//! - [`binlog`]: the binary log's decoder (I180, fit's I173): the events a replica reads and the
//!   files a server writes, their table maps and rows decoded to the sync role's values.
//! - [`source`]: the source `mysql` (I181 and I182, fit's I174 and I175), a snapshot of the
//!   tables read by key without locks, then the binlog followed as a replica, and a job's
//!   snapshot in chunks; [`conn`], the connection params it (and the sink, I183) takes.
//!
//! [`register`] adds the source to a registry. The sink (I183) builds on these.

use std::sync::Arc;

use akit_config::sync::Source as SourceConf;
use akit_sync::{Registry, Source};

pub mod binlog;
pub mod conn;
pub mod source;
mod source_gtid;
mod source_schema;
mod source_snapshot;
pub mod wire;

#[cfg(test)]
mod snapshot_tests;
#[cfg(test)]
mod source_fake;
#[cfg(test)]
mod source_tests;

pub use source::MysqlSource;

/// The modules' name.
pub const NAME: &str = "mysql";

/// The source's messages, in akit's sync logger.
fn log(level: source::LogLevel, msg: &str) {
    match level {
        source::LogLevel::Info => akit_observe::info!(Sync, "sync mysql: {msg}"),
        source::LogLevel::Warn => akit_observe::warn!(Sync, "sync mysql: {msg}"),
    }
}

/// Adds the source `mysql` to `r`.
#[must_use]
pub fn register(r: Registry) -> Registry {
    r.source_of(NAME, |s, reg| match s {
        SourceConf::Mysql(c) => {
            let s = MysqlSource::new(reg, c)?.with_log(Arc::new(log));
            Ok(Arc::new(s) as Arc<dyn Source>)
        }
        other => Err(format!("{:?} is not the mysql source", other.name())),
    })
}
