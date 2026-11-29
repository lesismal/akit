# 测试用的 fit 同步 guest

[English](README.md) | [简体中文](README.zh-CN.md)

`src/wasm/tests/` 把 fit 自己的同步测试插件作为转换、编解码器、源和汇 `wasm`（I172）运行，按 akit 的 ABI 构建
（fit 的 ABI 改名之后，[决定 037](../../../../docs/decisions/037-akit-names.zh-CN.md)）：

| 文件 | fit 中的源码 | 构建方式 | 大小 |
| --- | --- | --- | --- |
| `sync-akit.wasm.gz` | `plugin/wasm/testdata/sync` 和 `plugin/wasm/guest`（fit `7daee573`，门禁固定的提交），`//go:wasmexport` 和 `//go:wasmimport` 的名字改名：akit 的 ABI（`akit_sync_*`，模块 `akit` 和 `akit_sync`）；一个丢弃、修改、拆分和路由记录的转换，也会故意死循环、增长内存、陷入、尝试 HTTP 或拒绝一条记录；一种自有行格式的编解码器；一个读取分页 HTTP API 的源；一个向 API 回发的汇 | `tools/plugin-guest.sh`：Go 1.27.3，`GOOS=wasip1 GOARCH=wasm -buildmode=c-shared -trimpath`，`gzip -9 -n` | 1.3 MB |

`tools/plugin-guest.sh` 从门禁固定提交处的 fit 检出目录（akit 旁边的，或 `FIT_DIR`）构建它以及 akit-plugin 的
`headers-akit.wasm.gz`，只把 ABI 的名字改名（`fit` 改为 `akit`，`fit_*` 改为 `akit_*`）；
`tools/plugin-guest.sh --check` 重新构建并比较。固定的提交移动时重新运行它。
