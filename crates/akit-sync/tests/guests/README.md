# fit's sync guest, for the tests

[English](README.md) | [简体中文](README.zh-CN.md)

`src/wasm/tests/` runs fit's own sync test plugin as the transform, codec, source and sink
`wasm` (I172), built for akit's ABI (fit's with its names renamed,
[decision 037](../../../../docs/decisions/037-akit-names.md)):

| File | Source in fit | Built with | Size |
| --- | --- | --- | --- |
| `sync-akit.wasm.gz` | `plugin/wasm/testdata/sync` and `plugin/wasm/guest` (fit at `7daee573`, the gate's pin) with the `//go:wasmexport` and `//go:wasmimport` names renamed: akit's ABI (`akit_sync_*`, modules `akit` and `akit_sync`); a transform that drops, changes, splits and routes records, or loops, grows, traps, reaches for HTTP or refuses a record on purpose; a codec of a line format of its own; a source reading a paged HTTP API; a sink posting to one | `tools/plugin-guest.sh`: Go 1.27.3, `GOOS=wasip1 GOARCH=wasm -buildmode=c-shared -trimpath`, `gzip -9 -n` | 1.3 MB |

`tools/plugin-guest.sh` builds it, and akit-plugin's `headers-akit.wasm.gz`, from a fit checkout
(beside akit's, or `FIT_DIR`) at the gate's pin, renaming the ABI's names only (`fit` to `akit`,
`fit_*` to `akit_*`); `tools/plugin-guest.sh --check` builds them again and compares. Run it
again when the pin moves.
