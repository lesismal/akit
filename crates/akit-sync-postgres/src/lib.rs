#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's PostgreSQL (fit's `sync/postgres`): for now its client, [`wire`] (I184, fit's
//! I177 and its `sync/postgres/wire`), which the source (I185), the snapshot (I186) and the sink
//! (I187) build on.
//!
//! A connection is blocking and lives on a pipeline's thread (a source's, a sink's writer), never
//! an akio I/O thread: it reads and writes an akio connection through akit-sync-net's
//! [`Io`](akit_sync_net::Io), each wait bounded by a timeout and ended by the pipeline's
//! [`Ctx`](akit_sync::Ctx).
//!
//! Part of [akit](https://github.com/lesismal/akit); see `docs/dev-plan.md` for the iterations that
//! fill this crate in.

pub mod wire;
