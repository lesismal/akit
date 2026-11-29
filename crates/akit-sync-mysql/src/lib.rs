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
//!
//! The connectors (I181 to I183) build on both.

pub mod binlog;
pub mod wire;
