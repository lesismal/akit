#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's MySQL and MariaDB connectors (fit's `sync/mysql`).
//!
//! - [`binlog`]: the binary log's decoder (I180, fit's I173): the events a replica reads and the
//!   files a server writes, their table maps and rows decoded to the sync role's values.
//!
//! Part of [akit](https://github.com/lesismal/akit); see `docs/dev-plan.md` for the iterations that
//! fill this crate in.

pub mod binlog;
