# 更新日志

[English](CHANGELOG.md) | [简体中文](CHANGELOG.zh-CN.md)

## v1.0.1 (2026-12-31)

**akit** 补丁版本，底层升级至 **akio v1.1.1**（`552bcd9b2`），覆盖 Linux（`epoll` 与 `io_uring`）、macOS、musl、Helm 及安全扫描全套 CI 全绿通过。

### 修复与改进

- **akio v1.1.1**：将工作区全部 `akio-*` 依赖统一升级至 `v1.1.1`，包含 `epoll` / `io_uring` 中 `LoopShared::take_into` 的 `wake_pending` 丢唤醒竞态修复，以及 `akio-ws`、`akio-core`、`akio-bittorrent` 与 `akio-webrtc` 的稳定性修复。
- **akit-llm**：为网格集成测试中的 `active_router` 修改加锁串行化，消除并行测试干扰。
- **akit-sync-clickhouse**：放宽 ClickHouse 同步测试在高负载 CI Runner 下的 socket 与 HTTP 超时。
- **akit-cluster、akit-media、akit-tunnel、akit-proxy**：提升并发管理/集群/流媒体/隧道测试稳定性，并同步升级 GitHub Actions 流水线配置（Node 24 Actions、`rust-toolchain`、`cargo-deny`）。

## v1.0.0 (2026-12-29)

**akit** 首个稳定版本，基于 **akio v1.1.0** 构建，Rust MSRV 1.88+，自身代码全程 `#![forbid(unsafe_code)]`。

### 核心特性

- **边缘代理与运行时核心**
  - 基于 `akio v1.1.0` 的每核一线程事件驱动引擎（每个监听器独立选择 `io_uring` 或 `epoll`、`SO_REUSEPORT`，通过无锁运行时图切换实现零中断热重载）。
  - 支持 HTTP/1.1、HTTP/2（`h2`/`h2c`）与 HTTP/3（QUIC）监听器，支持 WebSocket（含扩展 `CONNECT`）与 gRPC 代理。
  - 反向代理支持多种负载均衡策略、主被动健康检查、重试、流量拆分与镜像、会话粘滞 Cookie、内网 SSRF 防护（`upstreams[].deny_internal`）、HTTP/1 `max_chunks` 上限及 HTTP/2 令牌桶重置限速。
  - TLS 终结支持 SNI、双向认证（mTLS）、OCSP Stapling、ACME 自动签发（Let's Encrypt / ZeroSSL EAB，HTTP-01 / TLS-ALPN-01 / DNS-01，共享存储与按需签发）、顶层共享 `certificates`、顶层 `hosts` 以及 Linux kTLS 卸载（`engine.kernel_tls_offload` / `listeners[].tls.kernel_tls_offload`）。
- **处理器与中间件**
  - 内置处理器：`respond`、`static`、`proxy`、`fastcgi`、`webdav`（支持 Redis `shared_locks` 与媒体库目录）、`websockify`（WebSocket ↔ TCP 桥接，支持 `binary`/`base64` 子协议）、`forward_proxy`、`whip`/`whep`/`webrtc_proxy`、`httpflv`/`hls`/`stream_whip`/`stream_whep`、`vod`/`media_tokens`/`media_pages`、`bt_stream`/`bt_publish`/`bt_tracker` 与 `sync_ingest`。
  - 内置中间件：`rewrite`、`redirect`、`headers`、`rate_limit`、`concurrency_limit`、`body_limit`、`basic_auth`、`client_cert`、`forward_auth`、`circuit_breaker`、`compress`（gzip/brotli/zstd）、`jwt`、`cache`（内存 + 磁盘）、`allow`/`deny` 访问控制列表以及 `wasm`（Proxy-Wasm 插件）。
- **四层转发、服务发现与多格式配置**
  - TCP / UDP / SNI / SOCKS5 监听器，支持 PROXY protocol v1/v2 与可选 eBPF sockmap 零拷贝转发。
  - 服务发现 provider：Docker、Kubernetes（Ingress 与 Gateway API，支持 `allow_external_name_services`）、Consul、Consul KV 与 etcd。
  - 支持 `.conf`、YAML、JSON 三种配置格式（`akit validate`、`akit adapt`、`akit fmt`，支持 nginx / Caddyfile 转换），支持 **3838 / 3888** 个 v1 schema 字段。
- **Admin API、控制台、集群与扩展角色**
  - 冻结 Admin API v1 接口，支持 API Token、加密 Admin API TLS 隧道、Web 控制台与工作台、AI 助手（支持 `enabled` 开关、`write` 权限级别、WebDAV 工具、`admin_exec` 与 MCP 服务）。
  - 完整包含集群管理（`MemberExec` 与配置同步）、隧道（TCP/TLS/WS/QUIC/KCP/H2/H2C 传输）、LLM 网格、WebRTC/TURN/流媒体、BitTorrent 客户端与 Tracker（支持下载完成触发 `media_library` 重扫）以及覆盖 25+ 数据库/消息队列/存储/向量引擎的 Sync 数据同步流水线。
- **打包与部署**
  - 提供静态链接的 Linux musl（`amd64`、`arm64`）与 macOS（`amd64`、`arm64`）发布压缩包、distroless 多架构容器镜像、systemd 服务单元与 Helm Chart（`1.0.0`）。
