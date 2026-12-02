# 045：模块的代码只随模块链接

[English](045-optional-modules-link-alone.md) | [简体中文](045-optional-modules-link-alone.zh-CN.md)

状态：提议（2026-12-03），待审阅（[待审阅的决定](../decisions-pending.zh-CN.md)，第 355–365
行）。计划是[开发计划](../dev-plan.zh-CN.md#i215-模块的代码只随模块链接)中的 I215；它跟随
[fit 的决定 038](https://github.com/lesismal/fit/blob/main/docs/decisions/038-optional-modules-link-alone.zh-CN.md)
（fit 的 I244）。

## 背景

`akit build -with/-without`（I70）挑选 akit 注册的模块 crate，但 `akit` crate 和 `akit-admin`
直接依赖每个可选 crate：BitTorrent 角色、sync 及其连接器、媒体角色、缓存、WebRTC、隧道和 LLM
角色、集群管理端和助手，用于它们的 Admin API 端点、控制台接线、指标和命令（`akit bt`、
`akit sync`、`akit cluster`、`akit media-token`）。`-without` 某个 crate 的构建把它的模块排除在
注册表之外，却仍然链接它的全部代码：只有静态文件和代理的 akit 和标准版一样大。fit 有同样的结构，
并在它的 I244 中拆开了。

## 决定

1. **akit 的核心不链接任何可选 crate。** 核心是不带 feature 的 `akit` crate、`akit-admin`、新的
   `akit-module`，以及它们之下的 crate（`akit-runtime`、`akit-listener`、`akit-config`、
   `akit-tls`、`akit-provider`、`akit-roles` 等）。`crates/akit/tests/no_optional_deps.rs` 用
   `cargo tree` 检查这一点，如同 fit 的 `TestNoOptionalDeps` 用 `go list -deps`。
2. **每个可选 crate 是 `akit` crate 的一个同名 feature**（`akit-bittorrent`、`akit-sync`、
   `akit-cluster` 等），都在其默认 feature `standard` 中。akit 的可执行文件用 `standard` 构建；
   `akit build -without <crate>` 生成的包以 `default-features = false` 加其余所有 feature 依赖
   akit，因此其可执行文件不链接该 crate 的任何代码。Rust 没有 `init`：`akit::standard()` 在各
   feature 之后列出 crate 的模块列表和它的包，生成的 `main` 把它们传给 `akit::main`。
3. **crate 给 akit 增加的东西是它导出的 `akit_module::Package`**：它的角色、子命令（列在
   `akit help` 中）、对配置的检查（`akit validate`、`run`、每次重载）、`GET /node` 为它列出的
   能力，以及 `akit run` 启动 Admin API 时调用的 `admin` 钩子。钩子向 `akit_admin::Options` 添加：
   端点、本地端点、流式前缀、按配置体上限读取请求体后立即应答的端点（`json_endpoints`）、
   `/config/check` 的漂移检查（`drift`）、控制台的媒体来源、集群的控制台模块和端点、助手
   （`assistant`，一个构造器）；并返回它在 API 之外启动的东西（`akit_module::Running`：API 开始
   监听时得到通知，akit 停止时关闭），例如集群管理端和成员的链接（fit 的 `cli.RegisterRunHook`）。
4. **两个可选 crate 之间共享的东西按名字传递，而不是互相链接**：`akit_module::Extras` 在各包的
   钩子之间传递核心类型的值（LLM 代理的地址给助手，管理端的级别上限和其用户页的设置函数给助手）。
   只有把集群的 `AssistantApi` 作为助手的 `Cluster` 需要两个 crate 的类型：这段粘合代码，以及带
   连接器 crate 的 sync 角色，放在 `akit` 的 `standard` 模块中，位于两个 feature 之后。
5. **命令共享的东西在核心中**：`akit_module::flags`（Go 的 `flag` 命令行）和
   `akit_module::adminclient`（按引导配置的 `admin` 访问 Admin API），如同 fit 的
   `cli/adminclient`。
6. **只改变结构。** 包在命令行启动、Admin API 启动和抓取 `/metrics` 时被读取；数据路径上的任何
   请求都不经过它们。crate 被构建进来时，端点、应答、命令、参数和指标名都与原来相同。

## 影响

- 不带某个 crate 的 akit 对其 Admin API 路径回答 404，不认识它的命令（`akit: unknown
  command`），并拒绝需要它的配置且指出其名：它不运行的角色的成员（`tunnel.hub: this akit was
  built without akit-tunnel, which runs this role`），没有 akit-cluster 时的 `admin.cluster` 或
  `admin.cluster_member`。没有 akit-assistant 时的 `admin.assistant` 在启动时提示一次（同 fit），
  控制台照常运行但没有助手。
- `GET /node` 列出构建进来的包的能力：带 akit-cache 时有 `cache` 和 `cache.prefix`，带 akit-sync
  时有 `sync`，新增的有带 akit-bittorrent 时的 `bittorrent` 和 `bittorrent.tracker_api`、带
  akit-media 时的 `media`（fit 的名字）。
- `akit help` 先列 akit 自己的命令，再列各包的命令（`media-token`、`bt`、`sync`、`cluster`），
  最后是 `version` 和 `help`。
- 控制台页面留在 akit-admin 中：它们是 fit 发布的原样 workbench（I214）。`GET /api/workbench`
  作为 `built` 发送的是各包的角色和能力（fit 的 `builtRoles`），因此不带某个 crate 的构建隐藏它的
  页面；不跟随 fit 的 `RegisterConsolePages`（不带 workbench 的构建拒绝控制台）。
- 对 I215 之前的版本做 `akit build -akit <revision>` 会被 cargo 拒绝（那时的 akit 没有这些
  feature），因为现在需要 akit 的 `standard()`。
- 移动代码会改变函数在可执行文件中的位置；需要的唯一测量是 HttpArena HTTP/1 与之前提交的 A/B，
  留给基准测试任务（规则 30）。
