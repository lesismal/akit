# Changelog

[English](CHANGELOG.md) | [简体中文](CHANGELOG.zh-CN.md)

## v1.0.1 (2026-12-31)

Patch release of **akit**, upgraded to **akio v1.1.1** (`552bcd9b2`) with full CI green across Linux (`epoll` & `io_uring`), macOS, musl, Helm, and Security scans.

### Fixed

- **akio v1.1.1**: upgraded all `akio-*` workspace dependencies from `v1.1.0` to `v1.1.1`, picking up the `LoopShared::take_into` `wake_pending` lost-wakeup race fix across `epoll` and `io_uring`, plus `akio-ws`, `akio-core`, `akio-bittorrent`, and `akio-webrtc` fixes.
- **akit-llm**: serialized `active_router` mutation in mesh integration tests to eliminate parallel test interference.
- **akit-sync-clickhouse**: scaled socket/HTTP timeouts in ClickHouse sync tests for heavily loaded CI runners.
- **akit-cluster, akit-media, akit-tunnel, akit-proxy**: stabilized concurrent admin/cluster/media/tunnel tests and upgraded GitHub Actions workflows (Node 24 actions, rust-toolchain, cargo-deny).

## v1.0.0 (2026-12-29)

First stable release of **akit**, built on **akio v1.1.0** with Rust 1.88+ MSRV and `#![forbid(unsafe_code)]`.

### Highlights

- **Edge Proxy & Core Runtime**
  - Thread-per-core I/O on `akio v1.1.0` (`io_uring` or `epoll` per listener, `SO_REUSEPORT`, zero-downtime live reload via lock-free runtime graph swap).
  - HTTP/1.1, HTTP/2 (`h2`/`h2c`), and HTTP/3 (QUIC) listeners, WebSocket proxying (including extended `CONNECT`), and gRPC proxying.
  - Reverse proxy with load balancing, passive & active health checks, retries, traffic splitting/mirroring, sticky cookies, SSRF protection (`upstreams[].deny_internal`), and HTTP/1 `max_chunks` + HTTP/2 token-bucket reset rate limiting.
  - TLS termination with SNI, mutual TLS, OCSP stapling, ACME (Let's Encrypt / ZeroSSL EAB, HTTP-01 / TLS-ALPN-01 / DNS-01, shared storage, on-demand TLS), shared top-level `certificates`, top-level `hosts`, and Linux kTLS offload (`engine.kernel_tls_offload` / `listeners[].tls.kernel_tls_offload`).
- **Handlers & Middleware**
  - Built-in handlers: `respond`, `static`, `proxy`, `fastcgi`, `webdav` (with Redis `shared_locks` and media library catalog), `websockify` (WebSocket ↔ TCP in `binary`/`base64` modes), `forward_proxy`, `whip`/`whep`/`webrtc_proxy`, `httpflv`/`hls`/`stream_whip`/`stream_whep`, `vod`/`media_tokens`/`media_pages`, `bt_stream`/`bt_publish`/`bt_tracker`, and `sync_ingest`.
  - Built-in middleware: `rewrite`, `redirect`, `headers`, `rate_limit`, `concurrency_limit`, `body_limit`, `basic_auth`, `client_cert`, `forward_auth`, `circuit_breaker`, `compress` (gzip/brotli/zstd), `jwt`, `cache` (memory + disk), `allow`/`deny` access lists, and `wasm` (Proxy-Wasm plugins).
- **L4, Providers & Config Formats**
  - TCP/UDP/SNI/SOCKS5 listeners with PROXY protocol v1/v2 and optional eBPF sockmap splicing.
  - Service discovery providers: Docker, Kubernetes (Ingress & Gateway API, including `allow_external_name_services`), Consul, Consul KV, and etcd.
  - Config formats: `.conf`, YAML, and JSON (`akit validate`, `akit adapt`, `akit fmt`, plus nginx/Caddyfile conversion), supporting **3838 / 3888** v1 schema fields.
- **Admin API, Console, Cluster & Extended Roles**
  - Frozen Admin API v1 surface with API tokens, encrypted Admin API TLS tunnel, Web Console & Workbench, and AI assistant (with `enabled` toggle, `write` level, WebDAV tools, `admin_exec`, and MCP server).
  - Cluster management (`MemberExec`, config sync), Tunnel (TCP/TLS/WS/QUIC/KCP/H2/H2C transports), LLM mesh, WebRTC/TURN/Media streaming, BitTorrent client & tracker (with `media_library` rescan on completion), and Sync pipelines across 25+ database/messaging/storage/vector connectors.
- **Packaging & Operations**
  - Static Linux musl (`amd64`, `arm64`) and macOS (`amd64`, `arm64`) release archives, distroless multi-arch container image, systemd units, and Helm chart (`1.0.0`).
