//! fit's sync plugin tests (`plugin/wasm/sync_test.go`, `syncabi_test.go`,
//! `syncbinary_test.go`), ported (I172).
//!
//! The guest is fit's own test plugin (`plugin/wasm/testdata/sync` on fit's guest package),
//! built for akit's ABI by `tools/plugin-guest.sh` (`tests/guests/sync-akit.wasm.gz`), and each
//! of its tests runs in both forms, binary and JSON, as fit's `eachGuest` runs them for its Go
//! guest; the ABI's misuses run through modules of the tests' own (`akit_plugin::encode`). Every
//! wait has a deadline.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    clippy::type_complexity
)]

mod abi;
mod guest;
mod support;
