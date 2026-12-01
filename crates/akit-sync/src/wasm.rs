//! WASM plugins for sync (I172, fit's I165 and the binary form of its I165b): the transform,
//! codec, source and sink `wasm`, a WebAssembly plugin each, run on akio-wasm's
//! [`InstancePool`](akio_wasm::InstancePool) (akio ADR-125), never on an akio I/O thread.
//!
//! The ABI is fit's (`plugin/wasm/sync.go`) with its names renamed as decision 037 renames
//! fit's request ABI: the host module `akit_sync` (fit's `fit_sync`) beside akit's request ABI
//! `akit`, and the exports `akit_sync_transform`, `akit_sync_decode`, `akit_sync_encode`,
//! `akit_sync_poll`, `akit_sync_write` and `akit_sync_form` (fit's `fit_sync_*`). No fit name is
//! kept as an alias, as the request ABI keeps none.
//!
//! Each export takes the length of its input, which the plugin reads with `input`, and returns
//! 0, 1 (a source with nothing more for now) or 2 (failed):
//!
//! ```text
//! input(buf, buf_len) i32  the call's input written to buf, up to buf_len bytes, and its
//!     length: the batch, the bytes to decode, or the checkpoint
//! record_emit(index, rec, rec_len)  a record, in canonical JSON, that the input's record index
//!     becomes (0 for decode and poll); indexes never go back
//! records_emit(buf, buf_len)  records in the binary form, each after the uvarint index
//!     record_emit takes
//! fail(index, msg, msg_len)  the input's record index failed, or, for -1, the call
//! output(buf, buf_len)  bytes encode makes, appended
//! checkpoint(buf, buf_len)  the checkpoint, JSON, a poll moves to
//! http_request(req, req_len) i32  a connector's HTTP request, as JSON {"method", "url",
//!     "headers": {name: value}, "body"}, to a host its allow_hosts lets it reach; the status,
//!     or -1 when it failed
//! http_response(part, buf, buf_len) i32  the last response's body (part 0), or the last
//!     request's error (part 1), as input writes them; -1 when there is none
//! http_header(name, name_len, buf, buf_len) i32  the last response's field, or -1
//! sleep(ms)  a connector waits, within its call's timeout
//! ```
//!
//! The plugin's config and its log are the request ABI's `request_get(5)` and `log`, which answer
//! in a sync call too. A plugin that exports `akit_sync_form(offered)` and takes the binary form
//! ([`crate::binary`]) reads its batches in it; one that does not reads canonical JSON.
//!
//! Every call is bounded: in time (`timeout`, a deadline on the call, past which it traps), in
//! memory (`max_memory_bytes`), in what it hands back (`max_output_bytes`), in what an HTTP
//! response hands it (`max_response_bytes`). A call that traps, overruns or misuses the ABI
//! fails, and its instance is made again for the next call; it never takes the process down. A
//! transform's and a codec's plugin may not make HTTP requests nor sleep.

mod host;
mod modules;
pub(crate) mod pool;

pub use modules::{WasmCodec, WasmSink, WasmSource, WasmTransform};

/// The host module of the sync ABI (fit's `fit_sync`).
pub const SYNC_MODULE: &str = "akit_sync";
/// The host module of akit's request ABI, whose `request_get` and `log` a sync plugin calls.
pub const HOST_MODULE: &str = "akit";
/// A transform's export.
pub const EXPORT_TRANSFORM: &str = "akit_sync_transform";
/// A codec's export that reads bytes.
pub const EXPORT_DECODE: &str = "akit_sync_decode";
/// A codec's export that writes bytes.
pub const EXPORT_ENCODE: &str = "akit_sync_encode";
/// A source's export.
pub const EXPORT_POLL: &str = "akit_sync_poll";
/// A sink's export.
pub const EXPORT_WRITE: &str = "akit_sync_write";
/// What a plugin that reads and writes records in a form besides their canonical JSON exports:
/// `akit_sync_form(offered)` returns the form it takes, at most the one offered, 0 for JSON.
pub const EXPORT_FORM: &str = "akit_sync_form";

/// What an export returns: done.
pub const SYNC_OK: u32 = 0;
/// What a source's export returns: caught up, nothing more for now.
pub const SYNC_CAUGHT_UP: u32 = 1;
/// What an export returns: failed.
pub const SYNC_FAILED: u32 = 2;

/// The records' canonical JSON.
pub const FORM_JSON: u32 = 0;
/// The binary form ([`crate::binary`]).
pub const FORM_BINARY: u32 = 1;

/// The longest checkpoint a source's plugin may set: 64 KiB.
pub const MAX_CHECKPOINT: u32 = 64 << 10;
/// The longest message, log line or field name a plugin may pass: 64 KiB.
pub const MAX_FIELD: u32 = 64 << 10;
/// A plugin's log lines a second, past which they are dropped.
pub const MAX_LOGS: u32 = 100;

#[cfg(test)]
mod tests;
