# akit development plan

[English](dev-plan.md) | [简体中文](dev-plan.zh-CN.md)

This plan breaks the [roadmap](roadmap.md) into small iterations. Each iteration is one piece of
work that fits in one working session and one commit or pull request: small enough that the code it
touches, its docs and its tests fit in one context.

- [How to work an iteration](#how-to-work-an-iteration)
- [Workspace layout](#workspace-layout)
- [Index](#index)
- [Benchmark and optimization status](#benchmark-and-optimization-status)
- [M0, foundations](#m0-foundations)
- [M1, the proxy core](#m1-the-proxy-core)
- [M2, dynamic config and TLS](#m2-dynamic-config-and-tls)
- [M3, gateway features](#m3-gateway-features)
- [M4, platform integration](#m4-platform-integration)
- [M5, caching and extensions](#m5-caching-and-extensions)
- [1.0](#10)
- [After 1.0](#after-10)
- [WebDAV](#webdav)

## How to work an iteration

**Pick one.** [Progress](progress.md) says where the work stands and which iteration is next.
Otherwise take the first iteration in the [index](#index) whose status is `todo` and whose
dependencies are all `done`. Iterations with no dependency between them may run in parallel, in
separate branches.

**Read only what it needs.** A session starts from:

1. [progress](progress.md), this file's index and the iteration's own section;
2. the [design principles](roadmap.md#design-principles) and [the rules](rules.md);
3. the crates listed under **Touches**, the akio crates and docs under **Read**, and the fit
   packages under **fit**: fit's code, tests and docs are the specification of what to build.

**Port, do not reinvent.** fit has already met each question an iteration raises. Its decision
notes (`fit/docs/decisions`), its tests and its config reference say what akit should do; akit
changes the *how* (akio's callbacks, Rust's ownership) and keeps the *what*. Where akit must differ,
the iteration records why in a decision note.

**Stay small.** Aim for at most about 1,500 changed lines, tests included. If an iteration turns
out bigger, stop at a working, tested point, split the rest into a new iteration (`I17b` and so
on) in both plan files, and finish the current one.

**Finish properly.** An iteration is done when:

- its **Done when** items hold;
- `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and the tests of the crates it
  touches pass, on macOS and on Linux with epoll and io_uring;
- nothing on the request path blocks an I/O thread, and every rule in [the rules](rules.md) holds;
- its status in the index is `done`, in both plan files, in the same commit;
- both progress files record what was built, how it was checked, where it differs from the plan,
  and which iteration is next;
- any decision it made is a note in `docs/decisions/NNN-title.md` and its Chinese twin.

**Session prompt.** A session can be started with:

> Implement iteration IXX from docs/dev-plan.md. Read docs/progress.md, the index and that
> iteration's section, docs/rules.md, and the fit code and tests it points to. Follow the rules;
> update both plan files and both progress files when done.

**When akio falls short**, the iteration does what does not depend on the gap, writes the gap in
[akio API requests](akio-api-requests.md), and records any stopgap in the progress files.

## Workspace layout

Set up in I01 and filled in by later iterations. Names may change; each iteration should touch as
few crates as it can. fit's package of the same role is given for reference.

| Crate | Role | fit |
| --- | --- | --- |
| `akit` | the binary: `run`, `validate`, `adapt`, `fmt`, `store`, `build` | `cmd/fit`, `cli` |
| `akit-config` | the config model, strict readers for JSON, YAML and .conf, validation | `config`, `schema` |
| `akit-runtime` | module registry, compile, the graph and its swap | `runtime`, `module` |
| `akit-listener` | listeners, TLS and QUIC entry points, mux | `listener` |
| `akit-router` | matchers, priorities, the expression language | `router` |
| `akit-middleware` | built-in middlewares | `middleware` |
| `akit-handler` | `respond`, `static`, `redirect`, FastCGI and other handlers | `handler` |
| `akit-proxy` | the HTTP, WebSocket and gRPC reverse proxy | `handler/proxy` |
| `akit-upstream` | upstream pools, balancing, health checks | `upstream` |
| `akit-l4` | TCP and UDP proxying, SNI routing, PROXY protocol | `l4` |
| `akit-tls` | certificates: files, ACME, storage, OCSP, on-demand | `tlsmgr` |
| `akit-admin` | the Admin API, the console and its logins (I89–I91), the file provider | `admin`, `app/console`, `login`, `app/workbench` |
| `akit-module` | what an optional crate adds to the command line and the Admin API, the commands' flags and Admin API client (I215) | `module`, `cli/adminclient` |
| `akit-provider` | Docker, Kubernetes, Consul, etcd | `provider` |
| `akit-observe` | logs, metrics, tracing | `observe`, `logs` |
| `akit-cache` | the response cache | `handler/cache` |
| `akit-plugin` | WASM plugins | `plugin` |
| `akit-access` | access lists: allow and deny lists compiled into ranges, policies (I85) | `access` |
| `akit-roles` | the roles beside the gateway: link tokens (I99), the host that runs them (I100) | `app`, `internal/linktoken` |
| `akit-webrtc` | the WebRTC roles: the TURN server, WHIP and WHEP, the media proxy (I110–I114) | `webrtc` |
| `akit-cluster` | cluster management: the manager of other akits, its members and their state (I132) | `cluster` |
| `akit-webdav` | the `webdav` handler: a directory served over WebDAV, on akio-webdav (I216–I221) | `handler/webdav` |
| `tests/e2e` | end-to-end tests of the binary | `test/e2e` |
| `tests/compat` | the fit config compatibility gate: pinned fixtures, field inventory | `templates`, fit-examples |
| `bench` | the harness, scenarios and reports | `bench` |

## Index

Status: `todo`, `doing` or `done`. The next free iteration number is I120 (I84 and I88, reserved for the
Logging and Access lists tracks, are unused; I95 and I96 are reserved for the Console track; I97
renamed fit's external names; I98–I109, I102b, I102c, I102d, I103b, I109b, I109c and I109d are the
Tunnel and LLM track; I110–I114 are the WebRTC track, and I115–I119 are reserved for it; I120–I126
are the Streaming and media auth track).
Tunnel and LLM track; I110–I114 are the WebRTC track, and I115–I119 are reserved for it).

| ID | Iteration | Depends on | Status |
| --- | --- | --- | --- |
| **M0** | | | |
| I01 | Workspace skeleton and CI | — | done |
| I02 | Config model v0 and the strict JSON reader | I01 | done |
| I03 | Core traits and the module registry | I01 | done |
| I04 | The runtime graph and its swap | I02, I03 | done |
| I05 | `akit run`: listeners and `respond` | I04 | done |
| I06 | CLI, signals and graceful shutdown | I05 | done |
| I07a | Compatibility gate I: pinned fixtures, field inventory, harness | I01 | done |
| I07b | Compatibility gate wired to validate | I02, I07a | done |
| I08 | Benchmark harness and baselines | I05 | done |
| **M1** | | | |
| I09 | TLS entry points from files | I05 | done |
| I10 | HTTP/3 entry point | I09 | done |
| I11 | Router v1: host and path | I04 | done |
| I12 | Static files I | I11 | done |
| I13 | Static files II | I12 | done |
| I14 | Upstream pools on the HTTP/1 client | I04 | done |
| I15 | Reverse proxy I: requests and headers | I11, I14 | done |
| I16 | Reverse proxy II: streamed bodies, linked backpressure | I15 | done |
| I17 | Reverse proxy III: timeouts, cancellation, trailers | I16 | done |
| I17b | Reverse proxy III b: header and idle timeouts, cancellation before the head, write stalls | I17, akio A36–A38 | done |
| I18 | HTTP/2 and h2c upstreams | I17 | done |
| I18b | HTTP/2 upstreams II: streams reset, timed and paced by akio | I18, akio A51–A53, A66 | done |
| I19 | Load balancing v1 | I14 | done |
| I20 | Passive health checks | I19 | done |
| I21 | Access logs | I15 | done |
| I22 | Reload on SIGHUP | I06 | done |
| I23 | The .conf reader | I02 | done |
| I24 | The YAML reader | I02 | done |
| I25 | M1 conformance and report | I09–I24 | done |
| **M2** | | | |
| I26 | Admin API I: load, read, versions | I22 | done |
| I27 | Admin API II: patch, rollback, auth | I26 | done |
| I28 | Listeners diffed at run time | I26, A1 | done |
| I29 | File provider | I26 | done |
| I30 | Certificate manager and storage | I09 | done |
| I31 | ACME I: account, orders, HTTP-01 | I30 | done |
| I32 | ACME II: TLS-ALPN-01, renewal, OCSP | I31 | done |
| I33 | Automatic HTTPS defaults | I32 | done |
| I34 | On-demand TLS | I33, A2 | done |
| I35 | Active health checks | I20 | done |
| I36 | Load balancing v2 | I19 | done |
| I37 | Prometheus metrics | I15 | done |
| I38 | M2 exit: churn test and staging certificate | I26–I37 | done |
| **M3** | | | |
| I39 | Matchers v2 and expressions | I11 | done |
| I40 | Rewrites, redirects, headers | I39 | done |
| I41 | Rate, concurrency and size limits | I39 | done |
| I42 | Basic auth and mTLS | I39 | done |
| I43 | ForwardAuth | I42 | done |
| I44 | JWT and JWKS | I42 | done |
| I45 | Retries, circuit breakers, route timeouts | I17 | done |
| I46 | Weighted services, mirroring, failover | I45 | done |
| I47 | Compression | I16 | done |
| I48 | The rest of fit's middlewares | I40 | done |
| I49 | WebSocket proxying | I17 | done |
| I50 | gRPC proxying | I18 | done |
| I51 | TCP and UDP proxying | I05 | done |
| I51b | The eBPF sockmap relay | I51 | done |
| I52 | SNI routing and PROXY protocol | I51, A4, A5 | done |
| I53 | Many protocols on one port | I52 | done |
| I54 | Upstream TLS | I18 | done |
| I55 | SOCKS and CONNECT | I53 | done |
| I56 | M3 exit | I39–I55 | done |
| **M4** | | | |
| I57 | Provider framework and the effective config | I29 | done |
| I58 | Docker provider | I57 | done |
| I59 | Kubernetes Ingress | I57 | done |
| I60 | Kubernetes Gateway API and conformance | I59 | done |
| I61 | Consul and etcd | I57 | done |
| I62 | Shared certificate storage | I30, I61 | done |
| I63 | Dashboard | I37 | done |
| I64 | OpenTelemetry | I37 | done |
| I65 | Packaging | I06 | done |
| I66 | M4 exit | I57–I65 | done |
| **M5** | | | |
| I67 | Cache I: memory tier and RFC 9111 | I17 | done |
| I68 | Cache II: disk tier, locks, stale | I67 | done |
| I69 | Cache III: purge and tags | I68, I27 | done |
| I70 | `akit build` | I03 | done |
| I71 | WASM I: runtime and ABI | I03 | done |
| I72 | WASM II: the Proxy-Wasm subset | I71 | done |
| I73 | `akit adapt` and `akit fmt` | I23, I24 | done |
| I74 | nginx and Caddyfile converters | I73 | done |
| I75 | FastCGI | I16 | done |
| I76 | M5 exit | I67–I75 | done |
| **1.0** | | | |
| I77 | Fuzzing | I56 | done |
| I78 | Config reference and guides | I76 | done |
| I79 | v1 freeze and compatibility | I78 | done |
| I79b | The gateway examples the gate still refuses: `limits.max_pending_bytes`, h2c alone, `max_conns` by accepted connections | I79, akio A214, A168, A215 | done |
| I80 | Security review readiness | I77, I79 | done |
| I80b | Security hardening: the threat model's limitations and the review's findings | I80, the review | doing |
| **After 1.0** | | | |
| I81 | Log files: rotation by size and time, retention, compression; `access_log.rotate` | I21 | done |
| I82 | akit's own log: fit's `log`, its loggers, formats, files and zone | I81 | done |
| I83 | Log files on reload, and the Admin API's `/logs` | I82, I27 | done |
| **After 1.0: access lists** | | | |
| I85 | Access lists I: the lists, listeners and routes | I79, akio A3 | done |
| I86 | Access lists II: services and the forward proxy | I85 | done |
| I87 | Access lists III: the Admin API and the reference | I85 | done |
| **After 1.0: console and encrypted store** | | | |
| I89 | Console I: `admin.console` and its logins: users, lockouts, sessions; `akit hash-password` | I87 | done |
| I90 | Console II: the console's server: TLS, access, CSRF and origins, the Admin API in process | I89, I27 | done |
| I91 | Console III: the pages: fit's workbench, the schema, the raw editors and transfer, the Logs page | I90, I83 | done |
| I92 | The Admin API over TLS, off loopback (L1) | I27 | done |
| I93 | The encrypted store I: the `fitstore` format, `admin.store`, `akit store export` and `import` | I90, akio A230, A231 | done |
| I93b | The encrypted store II: `akit run` keeps the config in it; the console's password changes; the `store` format of `/config/export` and `/config/import` | I93 | done |
| I93c | The encrypted store III: `akit run -admin`, the store beside the config files | I93b | done |
| I94 | The Admin API's and the console's certificates read again when they change | I92 | done |
| **After 1.0: akit's names** | | | |
| I97 | akit's names: every external name that says "fit" says "akit" (decision 037) | I91, I92 | done |
| **After 1.0: tunnel and LLM** | | | |
| I98 | Tunnel and LLM I: `tunnel` and `llm` in the config | I79 | done |
| I99 | Link tokens: `akitt1.` tokens, proofs, registry and management | I98 | done |
| I100 | The roles in `akit run`: started, moved and stopped on the listeners' engine; one address, one server; the Admin API's `/tokens` and `akit token` | I99, I27 | done |
| I101 | Tunnel I: links, registration and tunnels over TCP | I99, I100 | done |
| I102 | Tunnel II: TLS links; pins; the hub's certificate kept | I101 | done |
| I102b | Tunnel II b: QUIC links | I102 | done |
| I102c | Tunnel II c: WebSocket links | I102b | done |
| I102d | Tunnel II d: the hub's QUIC handshake bounds; a listener's certificate read again when its files change | I102c | done |
| I103 | Tunnel III: the hub's calls and status, token expiry | I102c | done |
| I103b | Tunnel III b: the console socket and web proxies | I103 | done |
| I104 | LLM I: the mesh: frames, sessions, streams with credit, the handshake, hello, pools | I99, I100 | done |
| I105 | LLM II: the node: models, checks, calls forwarded upstream streamed both ways | I104 | done |
| I106 | LLM III: the hub: node table, models, picking and relaying | I105 | done |
| I106b | LLM III b: the hub's calls for the pages (`/hub/nodes`, `/hub/node/call`, `/hub/node/stream`), the node list's byte bound, the routes' counts (`/mesh/status`) | I106 | done |
| I107 | LLM IV: the proxy: the agents' API, API keys, routing, errors | I106 | done |
| I108 | LLM V: the node's management: hardware, GPUs, fixed actions and jobs | I105 | done |
| I109 | The roles' pages: their consoles and methods, edits written back; the hub's pages (I109b, I109c split) | I103, I107, I91 | done |
| I109b | The tunnel's node's and proxy's pages: their status, hubs, services, forwards and meta | I109 | done |
| I109c | The LLM roles' pages: `/api/me`, their methods (`/api/rpc`) and streams (`/api/stream`, Server-Sent Events) | I109, I106b, I108 | done |
| I109d | The LLM roles' methods their pages call that they lack: `/mesh/*` (dial, undial, kick, listen, limits, tokens), the proxy's (`/proxy/*`: its API, keys, models, nodes, profile, stats); the identity's `http_url` | I109c | done |
| **After 1.0: WebRTC** | | | |
| I110 | WebRTC I: `webrtc` in the config: `webrtc.turn`, `webrtc.media`, `webrtc.proxy`; the handlers `whip`, `whep` and `webrtc_proxy` | I79, I100 | done |
| I111 | WebRTC II: the TURN server on akio-turn, over UDP, TCP and TLS | I110 | done |
| I112 | WebRTC III: the TURN server on akio's hooks: port range, bandwidth, events, limits in place, drain | I111, akio A256–A258 | done |
| I113 | WebRTC IV: WHIP and WHEP, an SFU on akio-webrtc's `RtcServer` | I110 | done |
| **After 1.0: streaming and media auth** | | | |
| I120 | Streaming and media auth I: `media_auth` and `streaming` in the config | I79 | done |
| I121 | Media auth II: the policies, the checks of HTTP requests, `akit media-token` | I120 | done |
| I122 | Streaming I: the role's hub and its RTMP, RTSP and SRT listeners | I121, I100 | done |
| I123 | Streaming II: `httpflv` and `hls` | I122 | done |
| I124 | Streaming III: `streaming.webrtc`, `stream_whip` and `stream_whep` | I123 | done |
| I125 | The media pages: `media_pages`, its login and room API | I121, the WebRTC track's `whip` and `whep` | done |
| I126 | Media auth on `whip`, `whep` and `webrtc_proxy` | I121, the WebRTC track's handlers | done |
| I114 | WebRTC V: WHIP and WHEP proxied: `webrtc_proxy` and `webrtc.proxy` | I113, I14 | done |
| **After 1.0: media library and channels** | | | |
| I140 | Media library I: decision 043, `media_library` in the config | I120 | done |
| I141 | Media library II: the catalog: scans, items, probes on akio-media's `mp4`, the file pool, the parsed movies kept; the role `media_library`; the Admin API's `/media/library` | I140, I100 | done |
| I142 | Video on demand: `vod`, HLS from the sample tables, the file with ranges | I141, I121 | done |
| I143 | Media tokens: `media_auth`'s `keys` and `media_tokens` (fit's I119) | I121 | done |
| I144 | Playback URLs that expire: `url_signing`, sessions, `media_tokens`' `/urls` | I142, I143 | done |
| I145 | Channels: library items played as live streams, `streaming.channels` | I141, I123 | done |
| I146 | Push targets: `streaming.push` and a channel's `push` | I145 | done |
| I147 | Encrypted segments: `encrypt` on `vod` and on channels' HLS | I144, I145 | done |
| I148 | A video site: `media_pages`' `libraries`, `vod` and `channels`, the example, the guide | I144, I145 | done |
| I149 | The console's media library pages, and its files managed (fit's I138, I139) | I148 | done |
| I150 | BitTorrent I: `bittorrent.client` and `bittorrent.tracker` in the config, fit's fields, checks and clashes; what later iterations run refused as not supported yet | I98 | done |
| I151 | BitTorrent II: the tracker role and `bt_tracker` on akio-bittorrent's `TrackerServer`: HTTP and UDP, the allow-list, access, bounds, statistics, its console | I150, I100 | done |
| I152 | BitTorrent III: the client role on akio-bittorrent's `Client`: the state in `data_dir`, restore without a check, reloads in place or by a new client, its API and console | I150, I151 | done |
| I153 | BitTorrent IV: adding by URL and `watch_dir`, categories, the queue, disk checks | I152 | done |
| I154 | BitTorrent V: `alt_speed` schedules, per-torrent limits, the client's `access` and connection limits (akio A284) | I152 | done |
| I154b | BitTorrent V b: the client's `access`, its connection limits, a torrent's `max_conns` and `upload_slots`, on akio's A284 | I154 | done |
| I155 | BitTorrent VI: `bt_stream`, a file played while it downloads | I152 | done |
| I156 | BitTorrent VII: publishing a directory as torrents, `bt_publish` | I152 | done |
| I157 | BitTorrent VIII: the Admin API's `/bittorrent/...`, events, `akit bt`, metrics | I153 | done |
| I158 | BitTorrent IX: the client's and the tracker's pages | I157, I109 | done |
| I159 | BitTorrent X: RSS auto-download, the tracker store instances share, private trackers' passkeys | I153, I151 | done |
| **After 1.0: cluster management** | | | |
| I130 | Cluster I: `admin.node_id`, `admin.cluster` and `admin.cluster_member` in the config | I93c | done |
| I131 | Cluster II: what a member needs: `GET /node`, the node ID kept, `GET /schema` | I130 | done |
| I132 | Cluster III: the manager (`akit-cluster`): members and credentials in the store, fit's document; the poller; `/api/m/cluster/nodes`, `/test`, `/state` | I131 | done |
| I133 | Cluster IV: the Cluster pages: Overview, Nodes and a node's page; `docs/guides/cluster.md` | I132 | done |
| I134 | Cluster V: a member's own pages opened from the manager (`/api/n/<member>/...`) | I133 | done |
| I135 | Cluster VI: groups and operations on many | I133 | done |
| I136 | Cluster VII: templates; `/node/managed` | I135 | done |
| I137 | Cluster VIII: rollouts with health gates | I136 | done |
| I138 | Cluster IX: drift and alerts; `/config/check` | I137 | done |
| I139 | Cluster X: users, roles and the audit log | I137 | done |
| I139b | Cluster XI: members behind NAT, linking out | I132 | done |
| I139c | Cluster XII: metrics, logs and certificates across members; `akit cluster` | I138 | done |
| **After 1.0: AI assistant** | | | |
| I160 | The assistant I: `admin.assistant` in the config, its settings and keys in the store, the module `ai` | I93c, I91 | done |
| I161 | The assistant II: the model client and the provider test | I160, I107 | done |
| I162 | The assistant III: the chat and the read tools | I161 | done |
| I162b | The assistant III b: `log_tail` on a ring of akit's own log, `access_log_sample`, `adapt_convert` | I162 | done |
| I163 | The assistant IV: proposals, levels and the audit log | I162 | done |
| I164 | The assistant V: skills | I162 | done |
| I165 | The assistant VI: Ask AI, migration and review | I163, I164, I74 | done |
| I166 | The assistant VII: the MCP server | I163, I164 | done |
| I167 | The assistant VIII: edits on the page | I163 | done |
| I168 | The assistant IX: the media library's tools and skills | I163, I164, I149 | done |
| I169 | The assistant X: across a cluster (fit's I153) | I163, I164, I139; I139c for three tools | done |
| **After 1.0: Sync** | | | |
| I170 | Sync I: records, pipelines and checkpoints (fit's I163) | — | done |
| I171 | Sync II: the built-in transforms (fit's I164) | I170 | done |
| I172 | Sync III: WASM plugins for sync (fit's I165, I165b but its benchmark) | I170, I171 | done |
| I172b | Sync III b: the WASM transform's benchmark (fit's I165b's) | I172 | done (the harness) |
| I173 | Sync IV: files as a source and a sink (fit's I166) | I170, I172 | done |
| I174 | Sync V: batch jobs, as DataX runs them (fit's I167) | I170 | done |
| I175 | Sync VI: Elasticsearch and OpenSearch as a sink (fit's I168) | I170, I174 | done |
| I176 | Sync VII: Elasticsearch and OpenSearch as a source (fit's I169) | I174, I175 | done |
| I177 | Sync VIII: ClickHouse as a sink and a source (fit's I170) | I174, I175 | done |
| I178 | Sync IX: HTTP as a source and a sink (fit's I171) | I170, I174 | done |
| I194 | Sync: S3 and compatibles as a source and a sink (fit's I187) | I174, I177 | done |
| I188 | Sync: a MongoDB client, BSON and OP_MSG (fit's I181) | I170 | done |
| I189 | Sync: MongoDB as a source (fit's I182) | I188, I174 | done |
| I190, I190b | Sync: MongoDB as a sink; one set of MongoDB connection params (fit's I183, I183b) | I188, I189 | done |
| I206 | Sync: a SQL Server client, TDS, authentication and queries (fit's I215) | I170 | done |
| I206b | Sync: SQL Server's Windows and Entra ID authentication (the rest of fit's I215) | I206 | done |
| I207 | Sync: SQL Server as a source (fit's I216) | I206, I174 | done |
| I208 | Sync: SQL Server as a sink (fit's I217) | I206, I207 | done |
| I209 | Sync: Doris and StarRocks as a sink and a source (fit's I218) | I174, I177 | done |
| I210 | Sync: Loki and OpenTelemetry logs as sinks (fit's I219) | I174, I178 | done |
| I211 | Sync: InfluxDB and TDengine as sinks (fit's I220) | I174, I178 | done |
| I179 | Sync: a MySQL client: connections, authentication and queries (fit's I172) | I170 | done |
| I180 | Sync: the MySQL binlog: events and values (fit's I173) | I179 | done |
| I181 | Sync: MySQL and MariaDB as a source (fit's I174) | I179, I180, I174 | done |
| I182 | Sync: the MySQL snapshot and its hand-over to the binlog (fit's I175) | I181 | done |
| I183 | Sync: MySQL and TiDB as a sink (fit's I176) | I179, I174 | done |
| I184 | Sync: a PostgreSQL client (fit's I177) | I170 | done |
| I185 | Sync: PostgreSQL as a source (fit's I178) | I184 | done |
| I186 | Sync: the PostgreSQL snapshot (fit's I179) | I185 | done |
| I187 | Sync: PostgreSQL as a sink (fit's I180) | I184, I174 | done |
| I191 | Sync: a Kafka client (fit's I184) | I170 | done |
| I192 | Sync: Kafka as a source and a sink (fit's I185) | I191, I174 | done |
| I192b | Sync: Kafka's change-event codecs; TiDB through TiCDC (the rest of fit's I185) | I192, I179 | done |
| I193 | Sync: Redis as a source and a sink (fit's I186) | I170, I174 | done |
| I195, I195b | Sync: the Admin API and `akit sync`; connection tests (fit's I188, I188b) | I170, I174 | done |
| I196 | Sync: metrics, logs and dead letters (fit's I189) | I195 | done |
| I197 | Sync: the console's Sync pages (fit's I190) | I195, I196 | done |
| I198 | Sync: exactly once into transactional sinks (fit's I191) | I183, I187, I208 | done |
| I199 | Sync: the interoperability and recovery matrix (fit's I192) | the connectors | done |
| I200 | Sync: the benchmarks' harness, the runs the maintainer's (fit's I193) | I199 | done (the harness) |
| I201 | Sync: Sync's documentation and examples (fit's I194) | I199 | done |
| I202 | Sync: RabbitMQ as a source and a sink (fit's I211) | I170 | done |
| I203 | Sync: NATS JetStream as a source and a sink (fit's I212) | I170 | done |
| I204 | Sync: Apache Pulsar as a source and a sink (fit's I213) | I174, I191 | done |
| I205 | Sync: MQTT as a source and a sink (fit's I214) | I170, I174 | done |
| I212 | Sync: vector databases as sinks: Milvus and Qdrant (fit's I221) | I174, I178 | done |
| I213 | Sync: the second round in the matrix and the docs (fit's I222) | I199, I202-I212 | done |
| **After 1.0: following fit's console** | | | |
| I214 | The console at fit 352b70dc: the redesign, reviewed saves, `page_fill`, common settings first, `built` (fit's I243, I245, I246 and the workbench's redesign) | I91, I167 | done |
| I215 | A module's code links only with the module (fit's I244) | I70 | done |
| **After 1.0: WebDAV** | | | |
| I216 | WebDAV: the `webdav` handler (fit's I237) | I12, akio A333 | done |
| I217 | WebDAV: the lock principal, `user_dirs`, `read_only_users` and `write_users` (fit's I238) | I216, I42 | done |
| I218 | WebDAV: the Admin API, metrics and the console's WebDAV page (fit's I239) | I217, I214 | done |
| I219 | WebDAV: data-plane tests, real clients in CI, the guide (fit's I240) | I218 | done |
| I220 | WebDAV: locks shared across instances in Redis, `shared_locks` (fit's I241) | I219 | done |
| I221 | WebDAV: a media library served read-only, `library` (fit's I242) | I219, I142 | done |

Status: `todo`, `doing` or `done`. The next free iteration number is I127 (I84 and I88, reserved for the
## Benchmark and optimization status

Every feature that [rule 24](rules.md) gives a benchmark (the hot path: same-run A/B; the data
plane off the hot path: micro-benchmarks of the crate) has a row here; the control plane (config
readers, CLI, Admin API, certificates, providers) has none. **Benchmarked** means akit's numbers
for it are measured and checked in; **Optimized** means work aimed at its cost was done and
measured, so appearing in a baseline alone is "benchmarked", not "optimized". A row not "yes" in
both columns is an open item for the benchmark tasks ([rule 30](rules.md)). A feature task adds
its iteration's row as "no" and names what to measure; a benchmark task updates it with the date,
commit and result.

| Feature | Iteration | Benchmarked | Optimized | Evidence or what is left |
| --- | --- | --- | --- | --- |
| Graph read per request | I04 | yes (2026-11-24, `c9d490a`, `crates/akit-runtime/benches/graph_read.rs`, numbers in [progress](progress.md)) | partial | The per-thread cached read was chosen by measuring it against an `Arc` clone and a mutex (4.06 ns on 1 thread, 8.78 ns on 16); no profile or tuning pass since. |
| Listeners and `respond`, HTTP/1.1 and h2c; idle connections | I05 | yes (2026-11-25, `9d9321e`, `bench/results/m1-2026-11-25-akio-fixes`; first 2026-11-24, `bench/results/baseline-2026-11-24`) | no | The M1 report (I25): fixed first over HTTP/1.1, HTTPS/1.1, h2c and h2; idle HTTP/1.1 1,144 bytes at 10k and 1,132 at 100k (fit 1,497 and 1,441, nginx 556 and 530). Left: a profile of both; fixed over h2c 7–8% below M0's baseline (a same-run A/B of `7c835ad` against `9d9321e`); idle HTTP/1.1 against nginx's; idle connections over h2c. |
| TLS entry points (HTTP/1.1 and h2 over TLS) | I09 | yes (2026-11-25, `9d9321e` with akio A172, `bench/results/m1-2026-11-25-akio-fixes`) | no | The M1 report: fixed and static first over HTTPS/1.1 and h2; idle TLS 12,942 bytes at 10k and 12,872 at 100k (fit 9,879 and 8,593, nginx 29,924 and 29,583). With akio as pinned (`dad77a7a`) the harness's wrk fails every handshake (A172). Left: handshakes a second against fit and nginx; idle TLS memory against fit's. |
| HTTP/3 entry point | I10 | no | no (not built yet) | Fixed over h3 against fit and Caddy. |
| Router v1: host and path lookup | I11 | no | no (built, not measured) | A micro-benchmark of the lookup (no allocation) and same-run A/B of fixed against I05's scan, with many routes. |
| Static files | I12, I13 | yes (2026-11-25, `9d9321e`, `bench/results/m1-2026-11-25-akio-fixes`) | no | The M1 report: first over HTTP/1.1, HTTPS/1.1 and h2 (1.2 to 3.8 times nginx's), 98% of fit over h2c. Left: precompressed twins and `sendfile` for large files; cache hits after akio's ADR-124 (the two-ring cache, `max_cache_bytes` evictions with many files); large files with `compress`, read and encoded on akio's file pool, against fit. |
| Upstream pools | I14 | yes (2026-11-25, through the proxy scenario, `bench/results/m1-2026-11-25-akio-fixes`) | no | The M1 report: connections reused, about 220 to the backend for 256 clients over HTTP/1.1. Left: waiting for a connection under a limit. |
| Reverse proxy: HTTP/1.1, streamed bodies, h2 and h2c upstreams | I15–I18 | yes (2026-11-25, `9d9321e` with akio A171, `bench/results/m1-2026-11-25-akio-fixes`) | no | The M1 report: third behind fit and nginx, 245k requests a second over HTTP/1.1, 230k over HTTPS/1.1, 238k over h2c, 221k over h2 (86–93% of the best), 27.5 µs of CPU a request against nginx's 18.2, p99 3.16 ms over HTTP/1.1 against fit's 2.20; with akio as pinned its memory grows by about 240 bytes a request of the route's timeout window (A171). Left: a profile of the per-request cost; large bodies both ways, with memory per request in flight; requests with trailers (I17's `Trailer` parsing per request); h2c upstreams (I18): requests a second and CPU a request against an HTTP/1.1 upstream, with many clients multiplexed on few connections, and the per-address lock that leases a stream (`akit_upstream::h2`); I17b's `CancelToken` and `on_gone` per proxied request; over h2c (I18b) akio's per-stream state and its header and idle timers (a clock read per DATA frame, a timer job per request), a held download and a paced upload against HTTP/1.1's. |
| Load balancing v1 and v2 | I19, I36 | no | no (built, not measured) | A micro-benchmark of each policy's pick (fit's `BenchmarkPick` and `BenchmarkPickNew`: the nine policies, a key hashed, a sticky cookie looked up), 1 and 16 threads; proxy A/B against a single server; same-run A/B of the proxy scenario with `round_robin` against `p2c`, `header_hash` and a `sticky_cookie` (the per-request key hashing and, for a first request, the `Set-Cookie` copied). |
| Passive health checks | I20 | no | no (built, not measured) | A micro-benchmark of recording a result on the request path. |
| Active health checks | I35 | no | no (built, not measured) | Off the hot path (a pick still reads one atomic per address): the probes' cost on a busy engine, thousands of addresses probed every second (http and tcp), with the probe timer's thread (the stopgap for akio A45); same-run A/B of the proxy scenario with a health check on and off. |
| Access logs | I21 | no | no (built, not measured) | Same-run A/B of fixed and proxy with logs on and off (json, and text or line), to a file and to `/dev/null`; lines dropped at full load with the default 4 MiB buffer and a slow disk; the per-request cost (the boxed response filter, the shard lock, formatting). |
| Log files: the sink, rotation, retention, compression | I81 | no | no (built, not measured) | Same-run A/B of fixed and proxy with the access log to a file with `rotate` (`max_bytes` 1 MiB, so it turns often, `compress` on and off) against the same file without it, against main before I81: the access log's writer hands each flush to the sink's queue (no copy) and the sink's thread writes it; lines dropped at full load with a slow disk (the sink's 1 MiB queue behind the log's 4 MiB buffer); the cost of a rotation under load (a rename, an open, a directory listed for retention) and of gzip on the compression thread (CPU per MiB, the queue of 16 under many rotations). |
| Certificates chosen per handshake (the resolver reading the graph) | I30 | no | no (built, not measured) | Full TLS handshakes a second with one and ten certificates, against I09's `sni_cert` and fit. |
| The HTTP-01 check on listeners in the clear | I31 | no | no (built, not measured) | Fixed over HTTP/1.1 and h2c, same-run A/B against main before I31 (a prefix comparison per request under `akit run`). |
| The certificate choice with TLS-ALPN-01 and OCSP staples | I32 | no | no (built, not measured) | Full TLS handshakes a second against I31, with and without a stapled response (the ALPN list read, and a second `Published` map for files with responders); the handshake's size with a response. |
| Prometheus metrics | I37 | no | no (built, not measured) | Same-run A/B of the fixed and proxy scenarios with `metrics` on and off (an inline route costs a thread-local read and three atomic adds; a proxied one also a boxed response filter until akio A29), and with the access log on too (one hook for both); a scrape with many routes and 64 threads (the per-thread shards). |
| OpenTelemetry | I64 | no | no (built, not measured) | Same-run A/B of the fixed and proxy scenarios with `telemetry.traces` off, on with `sample_ratio` 0 (a field lookup a request), and on with 1 (every request: its ids, a `traceparent` local, the span encoded into a thread's buffer and a shard lock); spans dropped at full load with the default 4 MiB queue and a slow collector; the export thread's cost; a micro-benchmark of `Tracer::sample` and `Tracer::end` (fit's `BenchmarkSample`, `BenchmarkEnd`). |
| Static musl release binaries | I65 | no | no (built, not measured) | The fixed and proxy scenarios with the release's static musl binary (`scripts/dist.sh`, musl's allocator) against a glibc build of the same commit, same-run A/B, alternating rounds: whether musl's allocator costs throughput or memory under many threads, and so whether a global allocator is worth a dependency ([decision 009](decisions/009-packaging.md)). |
| M4 exit: the full harness at the milestone's end; providers at rest | I66 | no | no | M4 changed no request path. Left for the benchmark task (rule 24's milestone end): the full harness with M4's build against fit, nginx, Caddy and Traefik, ranked as the [M4 report](../bench/results/m4-report-2026-11-25.md) ranks; same-run A/B, alternating rounds, of a serving akit with a Kubernetes or Docker provider watching but idle against the same config without one, and requests' p99 while a provider applies a new version every second. |
| Matchers v2 and expressions | I39 | no | no (built, not measured) | A micro-benchmark of `find_request` with matchers, expressions and path regexps (no allocation, `tests/no_alloc.rs`); same-run A/B against I39's base on the fixed scenario (one route, no matchers: within noise expected). |
| Rewrites, redirects, headers | I40 | partial (2026-11-25, `2a1422d`, [M3 report](../bench/results/m3-report-2026-11-25.md): `rewrite` +0.4, `headers` +0.5 µs a request on epoll (fit +0.3, +1.0); `redirect` 815k a second (fit 765k)) | no (built, not measured) | Same-run A/B on the proxy scenario of a route with `headers` (request and response changes) and `rewrite` against the same route without them; the cost per request of the response filter (a boxed closure and an `Arc` clone) and of the request fields kept in a context local (the stopgap until akio API request A33). |
| Rate, concurrency and size limits | I41 | partial (2026-11-25, `2a1422d`, [M3 report](../bench/results/m3-report-2026-11-25.md): `rate_limit` +0.2, `concurrency_limit` +0.4, `body_limit` -0.1 µs a request on epoll (fit +0.4, +0.4, +0.3), one key, 256 connections) | no (built, not measured) | Same-run A/B on the proxy scenario of a route with each limit set high enough never to refuse, against the route without it: `rate_limit` by ip and by header (a shard lock, a SipHash, a map lookup), with 1, 1000 and 1000000 clients' keys and 64 threads (the shards' contention), as fit's `BenchmarkRate`; `concurrency_limit` (two atomic operations on one shared line, and a boxed response filter with an `Arc` clone until akio A48); `body_limit` (nothing per request but a field lookup). |
| Basic auth and client certificates | I42 | partial (2026-11-25, `2a1422d`, [M3 report](../bench/results/m3-report-2026-11-25.md): `basic_auth` with a remembered password +0.7 µs, `client_cert` without a certificate +0.0 on epoll (fit +0.6, +0.4), HTTP/1.1) | no (built, not measured) | Same-run A/B on the proxy scenario of a route with `basic_auth` (a remembered password: a base64 decode, an HMAC-SHA-256 and the request's fields rewritten into a context local until akio A33) and with `client_cert` and `subject_header` (the subject cached per thread), against the route without them, over HTTP/1.1, h2 and h3; the first check of a password (a suspension and a hop to akio's pool and back) at a few hundred new users a second, and a flood of wrong passwords against remembered users' latency. |
| Forward auth | I43 | partial (2026-11-25, `2a1422d`, [M3 report](../bench/results/m3-report-2026-11-25.md): +20.4 µs a request on epoll against fit's +17.0, 97% of fit's requests a second, a fast auth service (nginx)) | no (built, not measured) | Same-run A/B on the proxy scenario of a route with `forward_auth` against a fast local auth service, against the route without it, over HTTP/1.1 and h2: the cost of the check (the auth request's fields built, a suspension, one exchange on the auth upstream's pool, the resume on the answer's I/O thread); latency and memory with thousands of requests waiting on a slow auth service, and the fast route's latency meanwhile. |
| JWT and JWKS | I44 | partial (2026-11-25, `2a1422d`, [M3 report](../bench/results/m3-report-2026-11-25.md): HS256, a token kept verified: +1.9 µs a request on epoll, +2.4 on io_uring, against fit's +1.1) | no (built, not measured) | Same-run A/B on the proxy scenario of a route with `jwt` against the route without it, over HTTP/1.1 and h2, by algorithm (HS256, EdDSA, ES256, RS256), with the token kept verified (a SHA-256 and a per-thread map lookup, the claims fields rewritten into a context local until akio A33) and verified anew (many distinct tokens: the signature check on the I/O thread), as fit's `BenchmarkJWT`; the latency of requests waiting for a JWK set fetch, and of other routes meanwhile. |
| Retries, circuit breakers, route timeouts | I45 | partial (2026-11-25, `2a1422d`, [M3 report](../bench/results/m3-report-2026-11-25.md): `circuit_breaker`, upstream healthy: +0.7 µs a request on epoll against fit's +1.1) | no (built, not measured) | Same-run A/B on the proxy scenario of a route with `retry` and with `circuit_breaker` against the route without them, upstreams healthy: per request, the budget's read (a deposit into a full budget writes nothing), the template kept for a replay (a clone of the outgoing fields and of a body up to 64 KiB, a boxed `Again`), the breaker's boxed response filter and its two atomic adds on shared step counters, with 64 threads (the counters' contention); and with an upstream failing half its requests: retries a second against the budget, and the breaker's open path. |
| Weighted upstreams, mirroring, failover | I46 | no | no (built, not measured) | Same-run A/B on the proxy scenario of a route with `upstreams` (two, by weight) and with `failover` against the route with `upstream`: the draw by weight and `available` read per request; with `mirror` at 100% against a fast mirror (a copy of the fields and body, a second exchange per request) and against a mirror that answers nothing (the bound of 256 held: the requests' latency and akit's memory), over HTTP/1.1 and h2. |
| Middlewares (the rest) | I48 | yes (2026-11-25, `2a1422d`, [M3 report](../bench/results/m3-report-2026-11-25.md), `bench/modules.sh`) | no | Every middleware against fit's on the proxy scenario over HTTP/1.1, akit on epoll and io_uring, one config both serve: each adds what it adds to fit within a microsecond, but gzip (+6.7 µs against +3.9), `wasm` (+13.6 against +6.4) and `forward_auth` (+20.4 against +17.0). Left: the same over h2 and h3, and a profile of the two that lag. |
| Compression | I47 | partial (2026-11-25, `8413090`, [M3 report](../bench/results/m3-report-2026-11-25.md): gzip of 1 KiB of JSON at fit's default level: +6.7 µs a request against fit's +3.9; a response left alone +0.8 against +1.2; HTTP/1.1 only) | no (built, not measured) | Against fit, each encoding, as I47 asks: the proxy scenario with `compress` in front, a whole JSON body and a stream of server-sent events, over HTTP/1.1 and h2, per encoding at fit's default levels (responses a second, server CPU, bytes on the wire); the cost of the filter on responses it leaves alone (an image) against no middleware; the memory of held compressed streams (1,000 at once); the static handler's copies against fit's (`compress` on a file kept in memory). |
| Rewrite and redirect regexps | I48 | no | no (built, not measured) | Against fit: the proxy scenario behind a `rewrite` with a `regexp` and `replacement` (matched and not matched) and a `redirect` with groups in `to`, requests a second and allocations per request, against no middleware; akio-regex's `captures` and `replace_all` on path-sized texts against Go's `regexp`. |
| WebSocket and gRPC proxying | I49, I50 | partly (2026-11-25, idle WebSockets at 10k, `bench/results/m1-2026-11-25-akio-fixes`: 4,452 bytes each, fit 5,916, nginx 22,275) | no (I49 and I50 built) | Against fit: WebSocket messages a second (small, echoed) and bytes a second (large) through akit from HTTP/1.1, h2 and h3 clients, memory per open WebSocket (idle, and with 64 KiB pending each way), and handshakes a second (a key generated, the upstream connection leaving the pool); I50: gRPC calls a second (unary, h2c and h2 upstreams) and messages a second on a stream each way, against fit. |
| TCP and UDP proxying, SNI routing, many protocols on one port | I51–I53 | no | no (I51–I53 built, not measured) | Against fit and nginx's `stream`, as I51 asks: TCP throughput (fit's `BenchmarkTCPProxy`, 256 KB echoed at a time, direct and through akit), connections a second, memory per idle connection; UDP datagrams a second and sessions at once; the per-service idle sweep on akit's timer thread with 10,000 connections (the stopgap for akio A78); the cost of sniffing on a shared port (I53). I52: connections a second through a listener that routes by SNI (the ClientHello read and parsed before the dial) against one that does not, and with a PROXY header read on accept and one sent upstream; HTTP/1.1 and h2c request rates on a listener with `proxy_protocol` against one without, and akio's ADR-118 cost (a `OnceLock::get` per request) on a listener without. |
| The eBPF sockmap relay | I51b | no | no (I51b built, not measured) | On the benchmark host as root (Linux 6.15+), against the same listener without `sockmap` and against fit: TCP throughput (fit's `BenchmarkTCPProxy`, 256 KB echoed at a time) and CPU per gigabyte, connections a second (the splice's cost on each: two `TCP_INFO` reads, the map's two inserts and the gate), and the latency of a small echo; the idle sweep on akit's timer thread with 10,000 spliced connections (three syscalls a socket a sweep) and the drain's polling as many close at once. |
| LLM roles: hub, node, proxy | I105–I107 | no | no (built, not measured) | Against fit's roles (fit with fit, akit with akit, and mixed), an OpenAI-compatible stub upstream: calls a second through proxy → hub → node → upstream, small and with 3 MiB bodies (streamed past 1 MiB); a streamed answer's first byte and its events' latency; 256 calls at once; the hub's CPU per call relayed; memory per call in flight on each role; a slow agent holding its own call only. |
| LLM mesh | I104 | no | no (built, not measured) | Against fit's mesh (fit with fit, akit with akit, and mixed): calls a second over one link and over a pool of links; a stream's bytes a second through one link at 256 KiB windows, and 64 streams at once; a slow reader holding its own stream only while the link's others go on (the window and the link's 64 KiB high water with its held reads); gzip's CPU per frame of 1 KiB and more; memory per idle link and per stream. |
| Tunnel: hub, node, proxy | I101–I103 (I102b, I102c, I103b) | no | no (built, not measured) | Against fit's tunnel (fit's hub with fit's node and proxy, the same three in akit, and mixed): bytes a second through one tunnel and through 64 at once over one link, plain, sealed with `body_password` and over TLS (I102), QUIC (I102b: the stream's send buffer and the wire's overflow queue, `LINK_QUEUE` together) and WebSocket (I102c); tunnels opened a second (a proxy's accept, `tunnel/open` through the hub, the node's dial); the hub's CPU per gigabyte passed; memory per idle tunnel and per link; a slow service holding one tunnel while the link's others go on (the windows alone pace a link, its queue bounded at fit's `LinkQueue`, A234); I103b: bytes a second through a web proxy and the hub's console socket (sealed both ways, 64 KiB a message), against fit's, and the hub's CPU per gigabyte of it. |
| WebRTC: TURN, WHIP and WHEP, the proxy | I111–I114 | no | no (not built yet) | Against fit's roles (fit's TURN server and media server against akit's, the same clients): the TURN relay's datagrams and bytes a second through one allocation and 1,000 at once, by channel and by indication, over UDP, TCP and TLS, coturn alongside; allocations made a second (the credentials checked, a relay bound); the CPU per gigabyte relayed and memory per idle allocation. WHIP and WHEP: one publisher's 4 Mb/s video forwarded to 1, 100 and 256 viewers (the CPU per viewer, the forwarding's latency, packets dropped), PeerConnections answered a second, memory per session; a slow viewer holding none of the others. The proxy: datagrams a second relayed through its port, sessions answered a second, memory per relay. |
| Streaming role and media auth | I121–I124 | no | no (built, not measured) | Against fit's role, and SRS or MediaMTX: one stream published over RTMP (ffmpeg `-re`, H.264 and AAC at 4 Mbit/s) played by 1, 100 and 1,000 players over RTMP, HTTP-FLV, HLS (fMP4 and MPEG-TS), RTSP and SRT: CPU, memory a player, egress throughput, packets dropped for slow players, time to the first frame; publishes and plays a second (the handshake and the auth check); a `media_auth` check per publish and per HLS segment with a static token, a signed token and a remembered bcrypt user. |
| Media library: VOD and channels | I141, I142, I145, I147 | no | no (not built yet) | Against fit's `vod` and nginx serving the same segments cut beforehand (fit's I133: each on CPUs 0–3, wrk on 8–15, a synthetic library): segments a second and RSS for fMP4 and MPEG-TS, from the cache and built from the parsed movie; the time to an item's first segment when nothing is cached (the `moov` read and parsed, the plan, the segment built); a scan's time and memory for 10,000 files; the parsed movies' memory an hour of film; with `url_signing`, a check a request; with `encrypt`, AES-128's cost a segment; channels: CPU a channel and a viewer. |
| Forward proxy: SOCKS and HTTP CONNECT | I55 | no | no (built, not measured) | Against fit (and nginx's `stream` for raw throughput): bytes a second through a SOCKS5 tunnel and an HTTP/1.1 CONNECT tunnel (256 KB echoed at a time, as fit's `BenchmarkTCPProxy`), tunnels opened a second (the handshake, the rules' checks, a name resolved on the pool and the `connected` check), memory per idle tunnel; the cost of SOCKS on a shared port (akio-mux's greeting rule beside HTTP and TLS) against HTTP alone; akio-socks's watchdog thread (the connect timeout added to it, ADR-119) with 10,000 tunnels. |
| Response cache | I67, I68, I69 | partial (2026-11-25, I76, `346ad8b`: the harness's `cache-hot` and `cache-zipf` against nginx and fit, and a stampede of 1,000 clients, in the [M5 report](../bench/results/m5-report-2026-11-25.md)) | no | Measured in I76: hits from memory through the harness (4 KiB; akit first, 1.5 times nginx over HTTP/1.1 and 6.2 times over h2c, 1.75 times for 100,000 paths, 12% to 23% ahead of fit) and one fetch for 1,000 clients on a cold key. Left, against fit, as I67 built it: hits from memory (a 4 KiB and a 1 MiB body, HTTP/1.1 and h2), misses kept through the proxy (a streamed body copied by the tap) against the proxy alone, the cost on requests the cache passes through (POST, `no-store` responses) against no middleware, the shards' locks under many keys and one hot key. I68: hits read back from disk (64 KiB and 1 MiB, the disk pool's threads and queue under many at once), writes to disk under a miss rate that fills `MAX_PENDING_WRITES`, a stampede of many clients on one key with the lock and with `disable_lock` (the waiters' suspend and resume, the timer per fetch), and stale-while-revalidate's background fetches. akio's ADR-116 tap: a tapped stream against an untapped one. I69: storing tagged responses (none and 32 tags) against untagged ones, and purges of a large zone by prefix and by tag while it serves (the shards' and the disk index's lock hold times). |
| FastCGI | I75 | no | no (built, not measured) | Against fit and nginx's `fastcgi_pass`, PHP-FPM (or a FastCGI application that answers at once) over TCP and a Unix-domain socket: requests a second and latency for a small page, HTTP/1.1 and h2; a 1 MiB upload and a 16 MiB download (memory per request in flight, the 64 KiB watermarks both ways); keep-alive reuse against a connection a request; the pool's queue under more clients than `max_conns`; the cost of `try_files` (a `stat` on akio's logical pool a candidate) against a route without it; the handler's sweep every 100 ms on akit's timer thread (A45's stopgap) over its exchanges at many requests a second. |
| WASM plugins | I71, I72 | partial (2026-11-25, I76, `346ad8b`: fit's `headers` plugin in akit and fit, HTTP/1.1 and h2c, in the [M5 report](../bench/results/m5-report-2026-11-25.md)) | no | Measured in I76 (`bench/run.sh -servers akit-wasm,fit-wasm -scenarios fixed,wasm`): fit's `headers` plugin costs akit 14.7 µs of CPU a request over HTTP/1.1, fit 6.8 µs (akio-wasm interprets, wazero compiles: akio API request A180, akio's W5); over h2c 2,048 requests in flight overrun the queue of 1,024 and both answer the rest 503 at once. Left: against fit (wazero's compiler) and none: a request through fit's `headers` plugin (Go guest) and through a no-op one (`fit_on_request` returning 0), HTTP/1.1 and h2, requests a second and latency, against the route without the middleware (the hand-off to the pool and back, the request copied, the call); the guest call alone on an instance (akio's W5: akio-wasm's interpreter against wazero's interpreter and compiler); the pool under more clients than `instances` (the queue, 503 past it); an instance remade after a trap (a Go guest's `_initialize`). Proxy-Wasm (I72): a request through the Proxy-Wasm Go SDK's `http_routing` (config `1`, the request unchanged) against fit and none, as fit's `BenchmarkProxyWasm`; a response through fit's `response` filter (`upper`) and the SDK's `http_headers`, the head held and the body filtered on the pool, a whole 4 KiB body and a streamed 1 MiB one, HTTP/1.1 and h2, against `response: none` and none. |
| Engine budget and client-only connection limit | I79b | partial (2026-11-26, akio `76a010c1`: akio's same-run A/B, in akio's docs/BENCHMARKS, "Engine budget and accepted-connection limit": HTTP/1.1, pipelined, h2c and TCP echo within 1% of akio's main on epoll and io_uring, with both settings off and on) | no (built, not measured in akit) | akio's side is measured. Left in akit: the fixed and proxy scenarios with the default `max_pending_bytes` (half the memory: the watcher thread, a relaxed load per read) against the same build with the budget removed (akio's `Live::set_max_pending_bytes(None)`), HTTP/1.1 and h2c; many slow clients (10,000 not reading a 1 MiB response) against fit: akit's RSS bounded by the budget, other clients' latency while it holds, and how fast they resume. |
| Config churn under traffic | I38 | no | no (tested, not measured) | The fixed and proxy scenarios, HTTP/1.1 and h2c, while the config is swapped every 10 ms through SIGHUP and the Admin API, against the same run with no swaps: requests a second, p99 latency and errors during the churn, and akit's RSS and descriptors after 100k swaps; the M2 report of the full harness (rule 24, a milestone's end). |
| Access lists | I85–I87 | no | no (built, not measured) | As fit's `BenchmarkAllows`: a policy's lookup (one list of 10, 10,000 and 1,000,000 prefixes from a file, and three lists chained) for IPv4 and IPv6 addresses, 1 and 16 threads, no allocation. Same-run A/B, alternating rounds, against the same config without `access`: connections a second through a listener refused or served at accept (akio's filter, A3: an `Arc` read and the lookup per accept) with a large deny list; the fixed and proxy scenarios over HTTP/1.1, h2c and h3 with a route's own access (checked per request: a graph read and the lookup) and without; a `tcp` service's connections a second decided by akit-l4's entry; a flood of refused `udp` datagrams (dropped at akio's filter, A220) against the served sessions' latency. |
| Console and encrypted store | I89–I93c | no | no (control plane) | The console is control plane (rule 24: no benchmark of its own), but it shares the host with the data plane. Same-run A/B, alternating rounds, of the fixed and proxy scenarios with and without a console being flooded with failed logins (bcrypt at cost 10 on its one-thread login pool, 16 waiting, the rest 503) and with a logged-in client polling `GET /api/m/admin/status` every second: the data plane's requests a second and p99 should not move. The console's own numbers, for the record: logins a second at costs 10 and 12; the workbench's first load (its 2.5 MB of files, from memory) over HTTP/1.1 and TLS. For I93: the store's key derivation at start (Argon2id at fit's 3, 64 MiB, 4 threads: time and peak memory), and a write's latency with a 4 MiB config (sealed, synced, renamed). |
| Cluster management: the manager's poller and calls to members | I132–I139c | no | no (control plane) | Control plane (rule 24), sharing the host with the data plane. Same-run A/B, alternating rounds, of the fixed and proxy scenarios on a manager polling 256 stand-in members every second (`max_concurrency` 8, `/node` and `/status` each) against none, and on a member polled every second against one not polled: requests a second and p99 should not move. For the record: a poll round's time for 256 members; a rolling rollout over 50 members in batches of 10 with 5 s gates, end to end; the manager's memory with 256 members and their states. |
| Sync: a pipeline's throughput | I170, I171, I173, I174, I175, I176, I177, I178, I188-I190b, I194, I195, I196, I204, I205, I206-I208, I209, I210, I211, I212 | no | no (built, not measured) | The data plane off the hot path (rule 24): micro-benchmarks of `akit-sync`. A `generate` pipeline into one and two `memory` sinks and into `stdout` (to a null writer): records a second and CPU a record at batch sizes 1, 50 and 500 and transactions of 1 and 10; the canonical JSON of a record (write and read, allocations a record); the queue's bound under a stalled sink (records and bytes held, RSS flat); the checkpoint's write (temporary file, fsync, rename, directory sync) at `checkpoint_interval` 1 ms against 5 s. Against fit's `BenchmarkPipeline` (`sync/pipeline_bench_test.go`) on the same host. I171: the transforms' chain per record (fit's seven transforms in a chain on an update of every value kind: time and allocations a record, against fit's `BenchmarkChain`, `sync/transform_test.go`), and a pipeline with and without a chain. I173: the file source's lines a second against Filebeat (one file and a thousand, 100-byte and 1 KiB lines, with the `line` and `json` codecs; CPU a line, files held open, the checkpoint's size), and the file sink's lines a second written and synced, rotating, against fit's `syncfile` benchmarks (`sync/file/bench_test.go`). I174: a batch copy against DataX: a chunked `generate` job of a million records into a `memory` sink (and, once they come, a database to a database) at `max_parallel` 1, 4 and 16, records a second and CPU a record, against fit's job and DataX on the same host; the chunk readers' and parallel writers' scaling, and the checkpoint's size with 100,000 chunks planned. I175: the `elasticsearch` sink's documents a second into Elasticsearch 8 and OpenSearch 2 (bulks of 500 and 5,000 records, one writer and a job's eight), CPU and bytes a document, against fit's sink on the same host; MySQL to Elasticsearch against Canal and Debezium (with I181). I176: the `elasticsearch` source's documents a second from Elasticsearch 8 and OpenSearch 2 (a snapshot of a million documents through a point in time at `page_size` 1,000 and 5,000, polls of a cursor, a job's slices at `max_parallel` 1, 4 and 16), CPU and bytes a document, against fit's source on the same host; Elasticsearch to Elasticsearch through a job against Logstash's elasticsearch input. I188-I190b: the `mongo` source's changes a second from a replica set of MongoDB 8 (a snapshot, then a change stream) and the `mongo` sink's documents a second into one (batches of 500 and 5,000 records, one writer and a job's eight), CPU a record, against fit's connectors on the same host. I177: the `clickhouse` sink's rows a second into ClickHouse 25.8 (batches of 500 and 5,000 records, `deletes` `flag` and `delete`, one writer and a job's eight), CPU and bytes a row, against fit's sink on the same host; the `clickhouse` source's rows a second (a snapshot of ten million rows by keyset at `page_rows` 10,000 and 100,000, polls of a cursor, a job's chunks at `max_parallel` 1, 4 and 16), against fit's source; MySQL to ClickHouse against Canal and Debezium (with I181). I178: the `http` source's records a second through `sync_ingest` (requests of 1, 100 and 1,000 NDJSON records, 1 and 64 clients, behind `basic_auth`) into a `memory` sink, and a request's latency to its answer at the acknowledgement, against fit's handler on the same host; the `http` sink's records a second to a stand-in endpoint (NDJSON and JSON arrays, batches of 500 and 5,000 records, one writer and a job's eight), CPU and bytes a record, against fit's sink. I194: the `s3` sink's records and bytes a second into MinIO and SeaweedFS (batches of 500 and 5,000 records, gzip on and off, one writer and a job's eight), CPU a record and the SigV4 signing's share of it, a large object's body streamed as the connection drains (RSS flat), against fit's sink on the same host; the `s3` source's lines a second from them (plain and gzipped objects, `range_bytes` 1 MiB and 8 MiB), against fit's source. I209: the `doris` sink's rows a second into Doris 2.1 and StarRocks 3.4 (batches of 500 and 5,000 records, JSON and CSV, through the frontend's redirect and to a backend directly), CPU and bytes a row, against fit's sink on the same host; the `doris` source's rows a second (a snapshot of ten million rows by keyset at `page_rows` 10,000 and 100,000, polls of a cursor), against fit's source; MySQL to Doris against Flink CDC (with I181). I211: the `influxdb` sink's points a second into InfluxDB 2.7 (APIs v2 and v1) and InfluxDB 3 Core (batches of 500 and 5,000 records, gzip on and off, one writer and a job's eight), CPU and bytes a point, the gzip's share of it, against fit's sink on the same host; the `tdengine` sink's rows a second into TDengine 3.3.6 in modes `schemaless` and `sql` (the same batches and writers), against fit's sink; MQTT to InfluxDB end to end once I205 is done. I206-I208: the `mssql` source's changes a second from SQL Server 2022 (a snapshot, then CDC and change tracking) and the `mssql` sink's rows a second into it (`MERGE` and bulk load, batches of 500 and 5,000 records, one writer and a job's eight), CPU a record, against fit's connectors on the same host. I210: files to Loki, fit's `files-loki` scenario (I200's harness): the `file` source into the `loki` sink (protobuf with snappy, and JSON; batches of 500 and 6,500 records), lines a second, CPU a line and RSS, against fit, Promtail 3.5.5 and Grafana Alloy 1.21.3 on the same host and a fresh Loki 3.5.5, counted from Loki's `loki_distributor_lines_received_total`; and the `otlp_logs` sink's log records a second into the OpenTelemetry Collector (protobuf and JSON, gzip on and off), against fit's sink. I212: the `qdrant` sink's points a second into Qdrant 1.15 and the `milvus` sink's entities a second into Milvus 2.5 standalone (vectors of 4, 768 and 1,536 dimensions; batches of 500 and 5,000 records, one writer and a job's eight; upserts and deletes), CPU and bytes a record, against fit's sinks on the same host; and the `embed` transform's records a second against a stand-in embeddings API answering at once and after 50 ms (`batch_records` 64 and 512, `max_parallel` 1, 4 and 16, every text new and every text cached), CPU, allocations and threads a batch, the cache's memory at `cache_bytes`, against fit's transform on the same host. I195: a pipeline's records a second before and after I195, whose meter takes two atomics a record read and a lock a mark moved. I196, to measure: the per-sink counters (records and bytes a batch written, relaxed atomics beside I195's meter), akit at `307b2d7a` against `80f0225a` (the commit before I196) in one run, records a second and CPU, with I200's harness: `bench/sync/run.sh -scenarios files,mysql-kafka -movers akit,akit-base -n 6 -base 80f0225a 307b2d7a` ([bench/sync](../bench/sync/README.md#two-akit-builds-in-one-run)). I205: the `mqtt` source's messages a second from Mosquitto 2 and EMQX 5 (QoS 0, 1 and 2, versions 3.1.1 and 5, `receive_maximum` 128 and 1,024, the sinks' acknowledgements going back as PUBACK and PUBREC) into a `memory` sink, and the `mqtt` sink's messages a second into them (QoS 1 and 2, `max_inflight` 64 and 1,024, one writer and a job's eight), CPU a message, against fit's connectors on the same host; MQTT to InfluxDB end to end. I204: the `pulsar` source's messages a second from Pulsar 4.0 standalone (a partitioned topic of four, a reader of each partition and a durable subscription, batches of 1 and 1,000 messages, LZ4 and zstd) and the `pulsar` sink's messages a second into it (batches of 500 and 5,000 records, `dedup` `read_back` against `off`), CPU and bytes a message and the read-back's cost at a producer's start, against fit's connectors on the same host. |
| Sync: against fit and the tools it stands in for (fit's I193 plan) | I200 | no | no (the harness built, not run) | fit's sync benchmark with akit among the movers ([bench/sync](../bench/sync/README.md)): `bench/sync/run.sh main` runs fit's plan, S1-S10 (files against Filebeat, files to Loki against Promtail and Alloy, MySQL to Elasticsearch and to Kafka against Canal and Debezium, PostgreSQL and SQL Server to Kafka against Debezium, a MySQL batch copy against DataX, RabbitMQ to Kafka against Kafka Connect), 3 rounds each, scored by fit's benchreport with where akit stands against fit and the rivals (rule 28); MQTT's two items (S8, S10) with akit since I205. |
| Sync: a WASM transform against the built-in, per record | I172, I172b | no | no (the harness built, not run) | The data plane off the hot path (rule 24): micro-benchmarks of `akit-sync`, fit's `BenchmarkSyncTransform`'s twin, run with fit's by `bench/sync-transform.sh` ([bench](../bench/README.md#the-wasm-transforms-cost)). A `wasm` transform renaming the namespace (fit's test plugin, mode `route`) against the built-in `route` doing the same, per record: time and the host's allocations, batches of 64 and 256, one instance and four, binary form and JSON (fit on the benchmark host: built-in 109 ns; binary form 3.38 / 1.15 µs on one / four instances for Go, 0.18 to 0.21 allocations; JSON 55.6 / 16.3 µs, 209 allocations). A `generate` pipeline through the `wasm` transform against one without, records a second. The plugin's start (Go's runtime in akio-wasm's interpreter) and its memory per instance. |
| The assistant: model calls and the chat's stream | I160–I169 | no | no (control plane) | Control plane (rule 24), but its model calls and chats share the listeners' engine. Same-run A/B, alternating rounds, of the fixed and proxy scenarios while 4 chats stream from a stand-in model as fast as it can (one browser reading slowly) against none: requests a second and p99 should not move. For the record: a chat's memory while its browser stops reading (bounded by the watermark, decision row 102); the time to the first event of a chat with a stand-in that answers at once; MCP calls a second of one token at `max_concurrent_calls`. |
| akio requests moved off their stopgaps (A12, A79, A45, A117, A30, A54, A29, A75, A78, A22, A170, A24, A49, A35, A148) | — (akio requests) | no | no (built, not measured) | Same-run A/B of the fixed and proxy scenarios, HTTP/1.1, h2c and h3, against main before these commits: the access log and metrics through the listener's response observer (`set_observed`, no allocation) against the boxed filter, and `limit_body` called on every request; the proxy's downloads framed by their length on HTTP/1.1 against chunked; layer 4 relays timed out by akio's per-connection idle timeout against akit's sweep (many idle connections); the sockmap relay through `akio::ebpf::Tunnel` (TCP throughput as root, as I51b's row); a health-check probe load on `akio::timer::after_send` against akit's old timer thread. |
| BitTorrent: client and tracker, `bt_stream` | I151, I152, I154b, I155 | no | no (built, not measured) | Against fit's roles (fit with fit, akit with akit, and mixed), on loopback and between two hosts: one torrent's download in MiB a second from one seeder and from several (TCP and uTP, encrypted and plain), the disk pool's queue under a slow disk, a restart's time to seeding with resume data and without, memory per torrent and per peer; the tracker's announces a second over HTTP and UDP with 100,000 torrents and 500,000 peers, and its memory; fit's `bench/bt.sh` against anacrolix and libtorrent as fit's I205 ran it. `bt_stream` (I155): a downloaded torrent's file streamed whole and by ranges, in MiB a second and requests a second, against fit's `bt_stream` and nginx serving the same file; a file streamed while it downloads (time to first byte of a range whose pieces are missing, from one seeder); the memory and slots held by 1,000 slow clients. |
| BitTorrent: the tracker's shared `store` | I159 | no | no (built, not measured) | Same-run A/B of the tracker's announces a second with and without `store` (Redis on loopback), and the cost of one round trip against a real Redis 6.2+, two instances sharing it. |
| Optional crates split from the core (structure only) | I215 | yes (2026-12-03, `18a1b907`, [`bench/results/ab-i215-2026-12-03`](../bench/results/ab-i215-2026-12-03/report.md)) | no (structure only) | No data-path code changed; code moved between crates changes where functions sit in the binary. Same-run A/B against `34c83777` (the commit before), HTTP/1.1, fixed, static and proxy, 5 alternating rounds (`bench/ab.sh`): fixed 804k against 804k requests a second (-0.1%), static 742k against 747k (-0.7%, from one round of B at 730k), proxy 257k against 258k (-0.3%), CPU a request and p99 alike; all within noise. The same over h2c, HTTPS/1.1 and h2 ([`ab-i215-h2c-https-2026-12-03`](../bench/results/ab-i215-h2c-https-2026-12-03/report.md)): every scenario and protocol between -0.5% and +0.1%, within noise. |
| WebDAV: the `webdav` handler | I216-I221 | yes (2026-12-03, `0ed68f7e`, [`bench/results/webdav-2026-12-03`](../bench/results/webdav-2026-12-03/report.md)) | no | Against fit `85a71a95` on one config, gpu51, two rounds, akit on epoll: GET 1 MiB and 64 MiB on par (1.03), 1 KiB 0.90; PUT 1 KiB and 1 MiB chunked on par, 64 MiB 0.71-0.85, bound by the disk (io_uring's 3.5-8 times was the disk's too; on `/dev/shm` akit's PUTs are 1.2-2.1 times fit's, epoll and io_uring on par); PROPFIND Depth 1 of 1,000 and 10,000 entries 3.1 and 2.8 times fit's, `library` 10.7; LOCK/UNLOCK 0.93 in memory, 0.80 with Redis (1.00 since akio's `LockSystem::release`, pinned at `bcc7879e`: UNLOCK looked its lock up twice); peak RSS 595 MB against 269, from PROPFIND of 10,000 entries (the multistatus built whole; streamed since akio's ADR-239, pinned at `5ac4ae9f`: PROPFIND of 10,000 entries peaks at 79 MB, 8 at a time, and 116 MB, 64 at a time, against 313 and 495). Left: the pool's queue under a slow disk, `library` against `vod`, Redis across a link, h2c and TLS. |
| Listener scheduling: akio's default (work stealing on epoll) against event loops | — (akio's A303, decision 91) | yes (2026-11-28, `e3473df3`, [`bench/results/ab-scheduling-2026-11-28`](../bench/results/ab-scheduling-2026-11-28/report.md)) | no | One binary, `AKIO_DEFAULT_SCHEDULING=event-loops` against unset, HTTP/1.1, 5 alternating rounds (`bench/ab.sh -env-a`): under work stealing `static` served 6.0% fewer requests a second (730k against 776k, every round), 1.8% more CPU a request, p50 0.36 ms against 0.16 but p99 0.58 ms against 1.25; the proxy served as many (+1.5%, within noise) at 18% more CPU a request (25.2 µs against 21.4), p99 1.09 ms against 3.83; peak anonymous memory alike (2.6–2.8 and 6.9–7.4 MiB). akit follows akio's default; the cost is for akio's work stealing to bring down, or for the maintainer to choose event loops. Left: h2c and TLS, and the full harness. |

## M0, foundations

### I01 Workspace skeleton and CI

- **Do**: the Cargo workspace with the crates of the [layout](#workspace-layout) as empty libraries
  and the `akit` binary; edition and MSRV as akio's; akio pinned by `rev`; `#![forbid(unsafe_code)]`
  in every crate; `clippy.toml`, `deny.toml`, `rustfmt.toml`; a `Makefile` (or `xtask`) with
  `check`, `test`, `test-changed`, `lint`; CI with fmt, clippy, tests on macOS and Linux (epoll and
  io_uring in Docker), cargo-deny, and a check that every `docs/*.md` has its `.zh-CN.md` twin.
- **Done when**: `make check` passes locally and in CI; an empty `akit --version` runs.
- **Touches**: everything new.
- **Read**: akio `Cargo.toml`, `deny.toml`, `clippy.toml`, `docs/rules.md`.
- **fit**: `Makefile`, `.github/workflows/ci.yml`.

### I02 Config model v0 and the strict JSON reader

- **Do**: Rust types for fit's top level (`listeners`, `routes`, `upstreams`, `admin`, `log`) and the
  `respond` handler; a JSON reader of akit's own (or one chosen by [decision 001](decisions/001-dependency-policy.md))
  that refuses unknown fields, duplicate keys and wrong types with the path of the error; `//` and
  `/* */` comments and trailing commas, as fit allows.
- **Done when**: fit's `hello` example in JSON loads; table tests cover every error kind with its
  path; the reader is fuzzed for a minute in CI.
- **Touches**: `akit-config`.
- **fit**: `config`, decision 001 (strict decoding).

### I03 Core traits and the module registry

- **Do**: the traits for listener, matcher, router, middleware, handler, service and upstream; the
  registry that maps a config name (`respond`, `proxy`, …) to a module's constructor, with
  provisioning that may fail and cleanup that runs on release. Modules are registered at compile
  time (no global mutable state).
- **Done when**: a test module registers, provisions from config and is cleaned up; an unknown
  module name is an error naming it.
- **Touches**: `akit-runtime`.
- **Read**: akio `Handler`, `Acceptor`, `akio-http` `Router` and `Middleware`.
- **fit**: `module`, `runtime`.

### I04 The runtime graph and its swap

- **Do**: `compile(config) -> Graph`, every module provisioned before the graph is published; the
  current graph behind an atomic pointer; a per-I/O-thread cache of it, refreshed by an epoch check,
  so requests bump no shared reference count; a graph released (its modules cleaned up) when the
  last request and connection holding it end.
- **Done when**: a test swaps graphs from another thread while requests run on several I/O threads,
  and every old graph is released exactly once; a micro-benchmark shows the per-request read costs
  no atomic RMW on shared memory.
- **Touches**: `akit-runtime`.
- **fit**: `runtime/graph*.go`, decision 004.

### I05 `akit run`: listeners and `respond`

- **Do**: listeners from the config on akio's `Engine` (HTTP/1.1 and h2c); the `respond` handler
  (status, headers, body); a route with no match answers 404.
- **Done when**: fit's `hello` example answers `/hello` over HTTP/1.1 and h2c in an e2e test.
- **Touches**: `akit-listener`, `akit-handler`, `akit`.
- **Read**: akio `Engine::builder`, `akio-http` server.

### I06 CLI, signals and graceful shutdown

- **Do**: `akit run`, `akit validate`, `akit version` with fit's flags (`-c` repeated, files and
  directories); SIGINT and SIGTERM shut down gracefully with a drain timeout; exit codes as fit's.
- **Done when**: e2e tests cover validate errors, multiple `-c`, and a shutdown that lets an
  in-flight request finish.
- **Touches**: `akit`.
- **fit**: `cmd/fit`, `cli`.

### I07a Compatibility gate I: pinned fixtures, field inventory, harness

Split from I07 so that the half that needs no config model runs beside I02.

- **Do**: fit's `templates/` (all three formats, as files and as `conf.d` directories) and every
  config of fit-examples copied into `tests/compat/fixtures/` at pinned commits, with their
  licences, `SOURCE.md` and a script that moves the pin; the inventory of every field path fit
  accepts (`tests/compat/fit-fields.txt`), generated from fit's JSON Schema by a dev tool; the
  harness that enumerates the fixtures and judges each outcome (valid, or refused only with
  "not supported yet" naming a field of the inventory); `docs/compatibility.md` with the full
  inventory, generated, every field "not supported yet".
- **Done when**: the harness is tested with stand-in validators; `make check` checks that the
  inventory and its tables match the pin.
- **Touches**: `tests/compat`, `tools`, `docs/compatibility.md`.
- **fit**: `templates/`, `schema/fit.schema.json`, `docs/reference/config.md`; fit-examples'
  `examples_test.go`.

### I07b Compatibility gate wired to validate

- **Do**: turn on the `compat-gate` feature of `akit-compat`: its test calls
  `akit_config::from_json_file` on
  every fixture (`validate_with_akit_config` in `gate.rs`, extended to `conf.d` directories, and to
  .conf and YAML as I23 and I24 land); akit-config's errors name paths the harness matches against the inventory; each
  fixture either passes or fails only with "not supported yet: <field>"; settle what validation
  opens (the files and WebAssembly plugins examples name, relative to fit-examples' root) and the
  `https` example fit only adapts. A field read and then ignored fails the gate.
- **Done when**: the gate runs in CI (`make compat-gate`) and its report is checked in; the fields
  I02 reads are in `tests/compat/supported.txt`.
- **Touches**: `tests/compat`, `akit-config` (the error paths, if needed), CI.
- **fit**: `cli` (`validate`), fit-examples' `examples_test.go`.
- **As built**: no feature: the gate is an ordinary test that `make check` and CI's
  `cargo test --workspace` run. A fixture in a format akit has no reader for (.conf and
  `conf.d` until I23, YAML until I24) is a "format not supported yet" outcome; every outcome is a
  line of the checked-in `tests/compat/gate-report.txt`, which a run must reproduce
  (`make compat-bless` rewrites it). What validation opens for the examples moves to I23, the
  first iteration that reads them. See [progress](progress.md).

### I08 Benchmark harness and baselines

- **Do**: fit's harness (`bench/`) reused for akit: the same scenarios, configs and load generators,
  with akit and fit both servers under test beside nginx, Caddy and Traefik; scripts to cross-build
  for the host and run there; a same-run A/B script for hot-path changes.
- **Done when**: baselines for all five servers from the benchmark host are checked in with the host
  and commit recorded.
- **Touches**: `bench`.
- **fit**: `bench/README.md`, `bench/ab.sh`. **akio**: `tools/bench`, `quiet.sh`.

## M1, the proxy core

### I09 TLS entry points from files

- **Do**: TLS listeners with certificates and keys from files on `akio-tls`; ALPN choosing h2 or
  http/1.1; SNI choosing among several certificates; fit's TLS fields (versions, ciphers, client
  auth).
- **Done when**: e2e tests reach a route over HTTPS with HTTP/1.1 and HTTP/2, and by SNI.
- **Touches**: `akit-listener`, `akit-tls`.
- **Read**: `akio-tls` `ServerConfigBuilder::sni_cert`.

### I10 HTTP/3 entry point

- **Do**: HTTP/3 listeners on `akio-h3`, sharing the certificate source; `Alt-Svc` advertised on the
  TCP listeners for the same host.
- **Done when**: an e2e test reaches the same route over h3 and sees `Alt-Svc` on h2.
- **Touches**: `akit-listener`.
- **As built**: also touches `akit-config` (the `h3` protocol), `akit-tls` (one read of the
  files, two configurations), `akit-runtime` (`Graph::h3_tls`) and `akit` (the address it
  prints). HTTP/3 listens on the port the listener's TCP side has, as fit's; see
  [progress](progress.md).

### I11 Router v1: host and path

- **Do**: routes with host (exact, wildcard) and path (exact, prefix) matchers; explicit priority,
  then most specific first, as fit orders them; 404 when nothing matches. I05's router v0 has
  fit's rules by a scan of the routes: replace the scan with lookups by host and path. Paths are
  canonicalized first, as fit's listener does (dot segments and empty segments removed, a path
  that climbs above the root or hides a separator in an escape answered 400).
- **Done when**: fit's router table tests, ported, pass; a lookup does not allocate; fit's path
  canonicalization tests, ported, pass.
- **Touches**: `akit-router`.
- **fit**: `router`.

### I12 Static files I

- **Do**: the `static` handler on `akio-http`'s `Files`: root, index files, ETag, `Last-Modified`,
  conditional and range requests, MIME types; path traversal refused; file opens on a cache miss
  kept off the I/O thread.
- **Done when**: fit's static tests, ported, pass, including traversal attempts.
- **Touches**: `akit-handler`.
- **Read**: `akio-http` `files.rs`.

### I13 Static files II

- **Do**: precompressed twins (`.br`, `.zst`, `.gz`) by `Accept-Encoding`; `try_files` fallbacks;
  `sendfile` for large files; directory listing off by default.
- **Done when**: tests cover negotiation and fallbacks; a benchmark scenario uses it.
- **Touches**: `akit-handler`, `bench`.

### I14 Upstream pools on the HTTP/1 client

- **Do**: named upstreams (`upstreams`) with their servers; a pool per upstream on akio's HTTP/1
  client, on the same engine as the listeners where akio allows; limits on connections and on
  requests waiting for one; a pool that drains before it closes when its graph is released.
- **Done when**: tests cover the limits, a pool drained under load, and an upstream that refuses
  connections.
- **Touches**: `akit-upstream`.
- **Read**: `akio-http` `client.rs`.
- **fit**: `upstream`, decision 004.

### I15 Reverse proxy I: requests and headers

- **Do**: the `proxy` handler: the request forwarded to the pool, the response sent back; hop-by-hop
  headers removed; `X-Forwarded-For/-Proto/-Host` and `Forwarded` set; trusted proxies; `Host`
  passed or rewritten as fit's fields say.
- **Done when**: fit's header tests, ported, pass.
- **Touches**: `akit-proxy`.
- **fit**: `handler/proxy`.

### I16 Reverse proxy II: streamed bodies, linked backpressure

- **Do**: request bodies streamed to the upstream as they arrive and response bodies streamed back;
  `hold_reads` on one side while the other is above its watermark, resumed on `on_drain`; chunked
  and fixed lengths both ways; body limits.
- **Done when**: tests with a slow client and a slow upstream show bounded memory with large bodies
  both ways, on epoll and io_uring.
- **Touches**: `akit-proxy`.

### I17 Reverse proxy III: timeouts, cancellation, trailers

- **Do**: connect, header, idle and total timeouts with 502 and 504 as fit answers them; the upstream
  request cancelled when the client leaves; trailers passed through.
- **Done when**: fit's proxy conformance suite for HTTP/1.1, ported, passes.
- **Touches**: `akit-proxy`, `akit-upstream`.
- **Split**: what akio cannot do yet went to I17b.

### I17b Reverse proxy III b: header and idle timeouts, cancellation before the head, write stalls

- **Do**: the upstream's `response_header_timeout` and `response_idle_timeout` (akio API request
  A36); the upstream request cancelled when the client goes before the response's head, or, over
  HTTP/1, mid-upload (A37, A38); `limits.write_stall_timeout`, applied on reload too (A38).
- **Done when**: fit's `TestResponseHeaderTimeout`, `TestResponseIdleTimeout` and the rest of
  `TestClientAbort`, ported, pass.
- **Touches**: `akit-proxy`, `akit-upstream`, `akit-listener`, `akit-config`.
- **Split**: what akio's h2 client does not heed yet (the timeouts and the cancel over h2, akio API
  request A66) was checked by `akit_upstream::h2`'s tick until I18b, which hands them to akio.

### I18 HTTP/2 and h2c upstreams

- **Do**: upstreams over h2 and h2c on akio's `H2Client`, with per-stream backpressure and limits on
  streams per connection.
- **Done when**: the conformance suite passes against h2 and h2c upstreams.
- **Touches**: `akit-upstream`, `akit-proxy`.
- **Read**: `akio-http` `h2client.rs`.
- **Split**: what akio's h2 client cannot do yet went to I18b.

### I18b HTTP/2 upstreams II: streams reset, timed and paced by akio

- **Do**: replace I18's stopgaps in `akit_upstream::h2` with akio's h2 client: streams reset when
  given up, `response_timeout` armed by akio and request trailers sent (akio API request A51);
  h2 downloads held and uploads paced per stream (A52); each connection sized by the server's
  `SETTINGS_MAX_CONCURRENT_STREAMS`, the dial bounded by the upstream's `connect_timeout`, and
  `h2`'s fallback to HTTP/1.1 when ALPN does not choose h2 (A53); the response header and idle
  timeouts and the cancel token heeded by akio (A66), the tick's checks of them gone.
- **Done when**: the h2 proxy tests' `request_trailers` passes, and a slow client and a slow
  upstream show bounded memory over h2 as I16's tests show it over HTTP/1.1, on epoll and
  io_uring.
- **Touches**: `akit-upstream`, `akit-proxy`.

### I19 Load balancing v1

- **Do**: round robin, weighted round robin and least connections, with state per I/O thread where
  fit's results allow and shared where it must be.
- **Done when**: distribution tests match fit's expectations within their tolerance.
- **Touches**: `akit-upstream`.

### I20 Passive health checks

- **Do**: a server marked down after N failures within a window and back after its timeout, as
  nginx's `max_fails` / `fail_timeout`.
- **Done when**: tests cover marking down, recovery and all servers down.
- **Touches**: `akit-upstream`.

### I21 Access logs

- **Do**: structured access logs in fit's formats and fields, buffered per I/O thread and written by
  a bounded writer thread; a full buffer drops lines and counts them rather than block.
- **Done when**: tests cover the fields and a writer slower than the traffic.
- **Touches**: `akit-observe`.
- **fit**: `observe`, `logs`.

### I22 Reload on SIGHUP

- **Do**: SIGHUP builds a new graph and swaps it; a broken config leaves the running one; listeners
  whose address did not change are kept. New and removed listeners use A1 (done on akio `a9a620ab`;
  the `adopt_tcp` stopgap it used before is gone).
- **Done when**: an e2e test reloads under traffic with no failed request.
- **Touches**: `akit`, `akit-runtime`, `akit-listener`.

### I23 The .conf reader

- **Do**: fit's .conf format read into the same model, with errors at line and column; split files
  and directories as fit merges them; the compatibility gate's hook reads .conf files and
  `conf.d` directories with it, settling what validation opens for the examples (the files and
  WebAssembly plugins they name, relative to fit-examples' root, and the stand-in secrets), moved
  here from I07b.
- **Done when**: every .conf in fit's templates and fit-examples reads into the same model as its
  JSON twin.
- **Touches**: `akit-config`, `tests/compat`.
- **fit**: `docs/reference/fit.md`, `config` (the .conf parser), decision 021.

### I24 The YAML reader

- **Do**: YAML read into the same model, the subset fit accepts (decided with a note: a reader of
  akit's own or a crate, per decision 001).
- **Done when**: fit's YAML templates read into the same model as their JSON twins.
- **Touches**: `akit-config`.
- **fit**: decision 019.

### I25 M1 conformance and report

- **Do**: h2spec on the HTTP/2 entry point; the ported conformance suite on HTTP/1.1 and HTTP/2;
  benchmarks for static files and proxying; memory per idle connection at 10k and 100k connections.
- **Done when**: the M1 report, with *Where akit stands*, is checked in and the roadmap's M1 exit
  criteria hold.
- **Touches**: `bench`, `tests`.
- **Done** ([the M1 report](../bench/results/m1-report-2026-11-25.md)): h2spec 145/145; the
  conformance suite, `crates/akit/tests/conformance.rs`, passes (with akit-proxy's stopgap for
  A169); the benchmarks and idle memory at 10k and 100k are published, HTTPS/1.1 and the proxy's
  memory with akio's A172 and A171 (on akio branches, not pinned yet). Of the performance targets,
  static files meet theirs; the proxy's throughput and p99 and idle HTTP/1.1 and TLS memory do not
  yet.

## M2, dynamic config and TLS

### I26 Admin API I: load, read, versions

- **Do**: the Admin API on localhost or a Unix socket: load a whole config, read it, versions and
  ETags, with fit's paths and payloads.
- **Done when**: fit's Admin API tests for these paths, ported, pass.
- **Touches**: `akit-admin`.
- **fit**: `admin`, decision 005.
- **Done** (decision 006): on an akio engine of its own, loads applied by the control thread
  through I22's reload; a Unix socket since akio A23 (2026-11-25), closing a connection after a
  refused body waits on A24.

### I27 Admin API II: patch, rollback, auth

- **Do**: patch by path, roll back to an earlier version, optional auth, concurrent writers refused
  by ETag.
- **Done when**: tests cover conflicts, rollback and auth.
- **Touches**: `akit-admin`.
- **fit**: `admin`, decision 005's I25 update.
- **Done** (decision 006's I27 update): `PUT`, `PATCH` and `DELETE /config[/<pointer>]`,
  `POST /rollback/{n}`, `POST /reload` and `?dry_run=1`, each change made from the running config
  under the lock that orders applies; `admin.token_file`. TLS for the API, and with it an address
  off loopback, is not done; closing a connection after a 401 waits on A24.

### I28 Listeners diffed at run time

- **Do**: on a swap, new addresses bound, removed ones drained with a timeout, unchanged ones kept;
  as I22 does on SIGHUP (on A1, which removed the `adopt_tcp` stopgap). Depends on akio A1.
- **Done when**: a test adds and removes listeners under traffic with no failed request.
- **Touches**: `akit-listener`, `akit-runtime`.
- **fit**: `listener.Server.Reload`, `Plan` and `binding.same`; `listener/reload_test.go`.
- **Done**: on I22's runtime listeners, a listener is kept as fit's `binding.same` decides: its
  certificate files and `tls.acme` names may change (its manager serves the new ones), its client
  authorities are compared by content. A startup h3 listener still waits on A22; a request sent on
  an idle HTTP/1 connection as it is drained meets the close (A54).

### I29 File provider

- **Do**: watch the config files (by polling, as fit decided) and apply changes through the same
  path as the Admin API.
- **Done when**: tests cover edits, broken edits and removed files.
- **Touches**: `akit-admin`.
- **fit**: decision 006.

### I30 Certificate manager and storage

- **Do**: a certificate manager behind a trait, with a file system store and locks; certificates
  served per SNI from it; reloads without dropping handshakes.
- **Done when**: tests cover storage, locking and a certificate replaced under traffic.
- **Touches**: `akit-tls`.
- **fit**: `tlsmgr`.

### I31 ACME I: account, orders, HTTP-01

- **Do**: an ACME client of akit's own on `akio-crypto` (JWS, ECDSA) and `akio-x509` (CSR), run off
  the I/O threads; accounts, orders, HTTP-01 answered by the listeners.
- **Done when**: tests against Pebble issue a certificate.
- **Touches**: `akit-tls`.
- **fit**: decision 007.

### I32 ACME II: TLS-ALPN-01, renewal, OCSP

- **Do**: TLS-ALPN-01; renewal ahead of expiry with jitter and backoff; OCSP stapling.
- **Done when**: tests against Pebble cover TLS-ALPN-01 and renewal; stapling is checked.
- **Touches**: `akit-tls`.
- **Done**: TLS-ALPN-01, renewal by lifetime and by ARI (RFC 9773), OCSP stapling of ACME's
  certificates and of files' under trusted roots. Files' under the system's roots wait on akio
  A57; closing `acme-tls/1` connections after their handshake waits on A58.

### I33 Automatic HTTPS defaults

- **Do**: every host name in the config gets a certificate unless told otherwise; HTTP redirected to
  HTTPS; fit's defaults and opt-outs.
- **Done when**: a config with only a host name serves HTTPS against Pebble.
- **Touches**: `akit-tls`, `akit-runtime`.
- **Done**: fit's `auto_https` in `akit-config` (the listeners made or filled in when the config is
  read), the redirect in `akit-listener`'s dispatcher; a config naming only a host gets its
  certificate from Pebble through HTTP-01 on the `http` listener made and serves it on `https`.

### I34 On-demand TLS

- **Do**: certificates issued at handshake time for names an "ask" endpoint allows, rate limited.
  Depends on akio A2 (a certificate chosen by a callback that completes later).
- **Done when**: tests cover allowed, refused and rate-limited names, with the I/O thread never
  blocked during issuance.
- **Touches**: `akit-tls`.
- **Done**: fit's `acme.on_demand` and `tls.on_demand`; the handshake's `CertDone` waits while the
  ask (akio-http's asynchronous client) and the ACME workers take the name on; fit's bounds on
  asks, rate, names and idle names; tests against Pebble through real handshakes.

### I35 Active health checks

- **Do**: HTTP and TCP probes with intervals, thresholds and jitter, run on akio's clients.
- **Done when**: an upstream that stops answering leaves rotation within its window and comes back.
- **Touches**: `akit-upstream`.

### I36 Load balancing v2

- **Do**: random, P2C, consistent hashing on IP, header, cookie or URI, sticky sessions by cookie.
- **Done when**: distribution and stickiness tests pass.
- **Touches**: `akit-upstream`.

### I37 Prometheus metrics

- **Do**: per router, service and upstream; connection and pool gauges; reloads and certificate
  expiry; akio's engine metrics; fit's metric names.
- **Done when**: a scrape test checks the names and labels against fit's.
- **Touches**: `akit-observe`.

### I38 M2 exit: churn test and staging certificate

- **Do**: thousands of swaps under traffic; a Let's Encrypt staging certificate; the health window
  test.
- **Done when**: the roadmap's M2 exit criteria hold and the results are in progress.
- **Touches**: `tests`, `bench`.
- **Done**: the churn test (`crates/akit/tests/churn.rs`: 2000 swaps through SIGHUP and the
  Admin API under `akit run`, and through `Listeners::reload` in process on epoll and io_uring)
  and the health window test (`health_window.rs`) pass; a config with only a host name gets its
  certificate from Pebble (in Docker on the benchmark host) and serves HTTPS through `akit run`
  (`acme_m2.rs`). The churn found that every reload made every upstream's pool again (dialing
  each anew, its health reset): an unchanged upstream now keeps its pool, as fit's does. The same
  test against Let's Encrypt's staging CA (`AKIT_ACME_STAGING_NAME`) passed on a public host for
  a public name on 2026-11-26, the certificate issued by `(STAGING) Baloney Bulgur YE2`
  ([progress](progress.md)).

## M3, gateway features

### I39 Matchers v2 and expressions

- **Do**: method, header, query, remote IP and CIDR, regexp paths (`akio-regex`), and fit's
  expression language combining them; compiled at config time.
- **Done when**: fit's matcher tests, ported, pass; lookups stay allocation-free.
- **Touches**: `akit-router`.

### I40 Rewrites, redirects, headers

- **Do**: path rewrites, prefix stripping, redirects, request and response header changes, with
  values built at compile time.
- **Done when**: fit's tests for these, ported, pass.
- **Touches**: `akit-middleware`.

### I41 Rate, concurrency and size limits

- **Do**: rate limits by key (token bucket), concurrency limits, request size limits, with state
  sharded per I/O thread where exactness allows.
- **Done when**: tests cover each limit under, at and over.
- **Touches**: `akit-middleware`.

### I42 Basic auth and mTLS

- **Do**: Basic auth with hashed passwords checked in constant time; client certificates required
  per route.
- **Done when**: tests cover both, and hashes are checked off the I/O thread when they are slow
  (bcrypt).
- **Touches**: `akit-middleware`, `akit-tls`.

### I43 ForwardAuth

- **Do**: the auth request sent on akio's client; the request waits without holding the thread;
  headers copied as fit's fields say.
- **Done when**: tests cover allow, deny, a slow and a dead auth server.
- **Touches**: `akit-middleware`.

### I44 JWT and JWKS

- **Do**: JWT checked per request; JWKS fetched and cached by the control plane.
- **Done when**: tests cover algorithms, expiry, key rotation and a JWKS outage.
- **Touches**: `akit-middleware`.

### I45 Retries, circuit breakers, route timeouts

- **Do**: retries with budgets and idempotency rules; circuit breakers; per-route timeouts.
- **Done when**: tests cover each, including a body that cannot be replayed.
- **Touches**: `akit-proxy`, `akit-upstream`.

### I46 Weighted services, mirroring, failover

- **Do**: services that split by weight, mirror to a second service without waiting for it, and
  fail over.
- **Done when**: tests cover distribution, a slow mirror and failover.
- **Touches**: `akit-upstream`, `akit-proxy`, `akit-config`.

### I47 Compression

- **Do**: gzip, zstd and brotli negotiated per request, streamed, skipping compressed types.
- **Done when**: tests cover negotiation and streaming; a benchmark compares with fit.
- **Touches**: `akit-middleware`.
- **Read**: `akio-http` `compress`, `akio-deflate`, `akio-zstd`, `akio-brotli`.

### I48 The rest of fit's middlewares

- **Do**: every middleware fit's config reference lists that is not yet in akit (CORS, request IDs,
  IP headers and the like), each with its ported tests.
- **Done when**: the compatibility gate lists no middleware as unsupported.
- **Touches**: `akit-middleware`.
- **Built on**: akio API request A32 (ADR-115), added to akio by this iteration. What fit had that
  akit lacked, besides `cache` (I67) and `wasm` (I71), was `rewrite`'s `regexp` and `replacement`
  and the groups of `redirect`'s regexp in `to`.

### I49 WebSocket proxying

- **Do**: WebSocket proxied with backpressure both ways, from HTTP/1.1, HTTP/2 and HTTP/3 entry
  points to HTTP/1.1 upstreams.
- **Done when**: end-to-end tests with slow peers pass on each entry point.
- **Touches**: `akit-proxy`.
- **Read**: `akio-ws`.
- **Built on**: akio API requests A93 and A94 (ADR-113), added to akio by this iteration.

### I50 gRPC proxying

- **Do**: gRPC over h2c and TLS upstreams, trailers and deadlines carried, unary and streaming.
- **Done when**: end-to-end tests against grpc-go pass.
- **Touches**: `akit-proxy`.
- **Split**: the end-to-end tests are fit's, ported onto akio-grpc's client and server (fit runs
  them on fib's gRPC); a run against grpc-go, which needs a Go toolchain akit's CI does not
  have, is left to an interoperability task.

### I51 TCP and UDP proxying

- **Do**: layer 4 routes for TCP and UDP with linked backpressure and timeouts; the eBPF sockmap relay
  where the listener asks for it.
- **Done when**: tests with slow peers pass; a benchmark compares with fit and nginx's `stream`.
- **Touches**: `akit-l4`.
- **Split**: the eBPF sockmap relay went to I51b; the benchmark is the maintainer's (rule 30).

### I51b The eBPF sockmap relay

- **Do**: a `tcp` service's connections spliced in the kernel (akio's `ebpf::Relay`) where a
  listener asks for it and the kernel and privileges allow, falling back to I51's relay; idle
  timeouts kept from the sockets' byte counts.
- **Done when**: a field (fit has none: an akit extension, or one added to fit first) turns it on;
  tests on Linux 6.15+ as root cover splicing, the fallback and the idle timeout.
- **Touches**: `akit-l4`, `akit-config`.
- **Status**: done (2026-11-25): `listeners[].sockmap`, an akit extension
  ([decision 010](decisions/010-sockmap-relay.md)); akio's relay as pinned, reached through the
  doc-hidden `Conn::inner` until akio API request A170; see the progress log.

### I52 SNI routing and PROXY protocol

- **Do**: TLS routed by SNI without termination; PROXY protocol v1/v2 accepted and sent. Depends on
  akio A4 and A5.
- **Done when**: tests cover both, including a truncated or forged PROXY header.
- **Touches**: `akit-l4`, `akit-listener`.
- **Built on**: akio API requests A4 and A5 (ADR-095), and A105 (ADR-118: a request's peer from
  the PROXY header), added to akio by this iteration.

### I53 Many protocols on one port

- **Do**: a listener split by akio-mux into HTTP, TLS (terminated or passed by SNI), gRPC, SOCKS and
  custom protocols, with sniff limits and timeouts.
- **Done when**: one port serves HTTP/1.1, HTTP/2, TLS passthrough by SNI and SOCKS at once.
- **Touches**: `akit-listener`.
- **Split**: SOCKS on the shared port goes to I55, which builds fit's forward proxy (`socks` and
  `listeners[].socks`) and adds its akio-mux route; I53 serves HTTP/1.1, HTTP/2 (h2c and h2),
  HTTPS, TLS passthrough by SNI and raw TCP on one port, as fit's `sniff` does without `socks`.
  gRPC is HTTP/2's; the custom protocols are what the service without `server_names` takes.

### I54 Upstream TLS

- **Do**: TLS to upstreams with custom CAs, client certificates and SNI overrides.
- **Done when**: tests cover each.
- **Touches**: `akit-upstream`.
- **Built on**: akio API requests A108 and A109 (ADR-117), added to akio by this iteration.

### I55 SOCKS and CONNECT

- **Do**: forward proxying with `akio-socks` and HTTP CONNECT, with auth and limits.
- **Done when**: tests cover both with slow peers; one port serves SOCKS beside HTTP, TLS and
  `tcp` (carried over from I53: a `Rule::Socks5`/`Rule::Socks4` route in akit-listener's `sniff`).
- **Touches**: `akit-l4`, `akit-listener`, `akit-handler` (`forward_proxy`), `akit-config`.
- **Built on**: akio API requests A132 and A133 (ADR-119: a tunnel's upstream checked once
  connected, by the name asked for and both addresses; a connect timeout of its own; the SOCKS
  client from a trusted PROXY header), added to akio by this iteration.
- **Split**: "auth" is fit's: its forward proxy authenticates no one, and decides by `clients`
  and the destination rules, as akit does. HTTP CONNECT over HTTP/2 and HTTP/3, which fit's
  `forward_proxy` tunnels too, came with akio API request A134 (2026-11-25); until then such a
  CONNECT was answered 501.

### I56 M3 exit

- **Do**: conformance tests and benchmarks for every middleware; the M3 report.
- **Done when**: the roadmap's M3 exit criteria hold.
- **Touches**: `tests`, `bench`.
- **Status**: done (2026-11-25): every criterion holds; the
  [M3 report](../bench/results/m3-report-2026-11-25.md) has the module benchmarks against fit's
  (`bench/modules.sh`) and the full harness. `crates/akit/tests/workers.rs` (fit's `test/workers`)
  checks that no module blocks an I/O thread; the slow-peer tests added are a WebSocket's slow
  upstream and UDP's. No akio request, no decision note.

## M4, platform integration

### I57 Provider framework and the effective config

- **Do**: providers feeding the same compile path; fit's merge rules; an Admin API endpoint showing
  the effective config and where each part came from.
- **Done when**: tests cover merging and the endpoint.
- **Touches**: `akit-provider`, `akit-admin`.
- **fit**: decision 009.

### I58 Docker provider

- **Do**: Docker labels as config, followed through the events stream on akio's HTTP client over the
  Unix socket.
- **Done when**: the Docker Compose example routes services as they start and stop.
- **Touches**: `akit-provider`.
- **fit**: decision 010.
- **Status**: done (2026-11-24), with akio API request A135 (ADR-120); see the progress log.

### I59 Kubernetes Ingress

- **Do**: a watch client of akit's own (list and watch over HTTP/2), Ingress to routes.
- **Done when**: tests against a kind cluster route by Ingress.
- **Touches**: `akit-provider`.
- **fit**: decision 011.
- **Status**: done (2026-11-24), with no akio API request; its tests run against a fake API server
  over HTTP/2 and HTTP/1.1, as fit's do, not a kind cluster; see the progress log.

### I60 Kubernetes Gateway API and conformance

- **Do**: HTTPRoute, GRPCRoute, TLSRoute, TCPRoute, UDPRoute; the conformance suite.
- **Done when**: akit passes the `GATEWAY-HTTP` profile.
- **Touches**: `akit-provider`.
- **fit**: decision 012.
- **Status**: done (2026-11-25), with no akio request; fit's translation, statuses and their tests
  ported, against the fake API server as fit's; the conformance suite against a kind cluster is
  written up in [tests/conformance](../tests/conformance/README.md) and left to the maintainer;
  see the progress log.

### I61 Consul and etcd

- **Do**: service catalogues and KV config from Consul (HTTP) and etcd (its v3 API through the
  JSON gateway etcd serves on its client port, as fit's; first planned on `akio-grpc`).
- **Done when**: tests against both follow changes.
- **Touches**: `akit-provider`.
- **fit**: decision 013.
- **Status**: done (2026-11-24), with no akio request: both over akio's HTTP client, Consul with
  blocking queries, etcd with a streamed watch; see the progress log.

### I62 Shared certificate storage

- **Do**: certificate storage in Redis, etcd or Consul with locks, so instances share issuance.
- **Done when**: two instances share one certificate with one issuance.
- **Touches**: `akit-tls`.
- **fit**: decision 014.
- **Status**: done (2026-11-25), with no akio request: Redis spoken in RESP2 over akio's
  connections, etcd and Consul over akio's HTTP client; challenges shared behind fit's marker of
  challenges in progress; see the progress log.

### I63 Dashboard

- **Do**: fit's read-only dashboard pages served by akit.
- **Done when**: the pages show routers, services, upstream health, certificates and versions.
- **Touches**: `akit-admin`.
- **Status**: done (2026-11-24), with no akio API request; see the progress log.

### I64 OpenTelemetry

- **Do**: tracing with context propagated to upstreams; OTLP export of traces and metrics, batched
  off the I/O threads.
- **Done when**: traces reach a collector in a test.
- **Touches**: `akit-observe`.
- **Status**: done (2026-11-24), with no akio request: fit's tracer on akio's HTTP client
  ([decision 007](decisions/007-opentelemetry.md)); see the progress log.

### I65 Packaging

- **Do**: static musl binaries for Linux (amd64, arm64) and macOS builds; a container image; a Helm
  chart and systemd units as fit's.
- **Done when**: the release workflow produces them with checksums.
- **Touches**: `deploy`, CI.
- **Status**: done (2026-11-25), with no akio request: static musl binaries linked by `rust-lld`
  ([decision 009](decisions/009-packaging.md)); see the progress log.

### I66 M4 exit

- **Do**: conformance and the Compose example in CI; the M4 report.
- **Done when**: the roadmap's M4 exit criteria hold.
- **Status**: done (2026-11-25), with no akit code change and no akio request: the Gateway API's
  `GATEWAY-HTTP` core passes at v1.3.0 (33 passed, 0 failed, 0 skipped,
  [the report](../tests/conformance/reports/gateway-http-v1.3.0-2026-11-25.yaml)), and the Docker
  Compose example ([deploy/compose](../deploy/compose/README.md)) routes by labels as its
  containers are scaled, stopped and started; both in CI; the
  [M4 report](../bench/results/m4-report-2026-11-25.md); see the progress log.

## M5, caching and extensions

### I67 Cache I: memory tier and RFC 9111

- **Do**: `Cache-Control`, `Vary`, validators, `Age`; a bounded memory tier.
- **Done when**: RFC 9111 tests pass.
- **Touches**: `akit-cache`.
- **Status**: done (2026-11-24), on akio API requests A111–A113 (ADR-116); see the progress log.

### I68 Cache II: disk tier, locks, stale

- **Do**: a disk tier on the logical pool; cache locks so one miss fetches; stale-while-revalidate and
  stale-if-error.
- **Done when**: a stampede test makes one upstream fetch; disk I/O never runs on an I/O thread.
- **Touches**: `akit-cache`.
- **Status**: done (2026-11-24); the disk pool on `akio-pool` directly, a stopgap for akio API
  request A117; see the progress log.

### I69 Cache III: purge and tags

- **Do**: purge by key and tag through the Admin API.
- **Done when**: tests cover both.
- **Touches**: `akit-cache`, `akit-admin`.

### I70 `akit build`

- **Do**: build akit with the user's crates as modules (a generated workspace that registers them),
  as `fit build` does with Go modules; a module guide.
- **Done when**: an example module builds in and serves.
- **Touches**: `akit`, `docs`.

### I71 WASM I: runtime and ABI

- **Do**: choose the runtime (decision note: wasmi, wasmtime or other, measured against fit's
  wazero); fit's ABI; plugins on a pool of their own with time and memory limits.
- **Done when**: fit's header-editing plugin runs unchanged with a measured, bounded cost.
- **Touches**: `akit-plugin`.
- **fit**: decisions 017, 018.
- **Status**: done (2026-11-25), on akio's `akio-wasm` (ADR-125, W1-W4; akio API request A165) and
  `Context::req_mut` (A33), [decision 008](decisions/008-wasm-runtime.md); the cost is left to the
  benchmark tasks (rule 30, the row above); see the progress log.

### I72 WASM II: the Proxy-Wasm subset

- **Do**: the Proxy-Wasm subset fit supports.
- **Done when**: fit's Proxy-Wasm tests, ported, pass.
- **Touches**: `akit-plugin`.
- **fit**: decisions 018, 023.
- **Status**: done (2026-11-25), on akio's held heads and body filters (ADR-128, akio API requests
  A166 and A167), [decision 011](decisions/011-proxy-wasm.md); the cost is left to the benchmark
  tasks (rule 30, the row above); see the progress log.

### I73 `akit adapt` and `akit fmt`

- **Do**: conversion between .conf, YAML and JSON; formatting as fit's.
- **Done when**: round trips over fit's templates are lossless.
- **Touches**: `akit-config`, `akit`.

### I74 nginx and Caddyfile converters

- **Do**: converters for the subset fit converts, listing what they skipped.
- **Done when**: fit's converter samples give the same output.
- **Touches**: `akit-config`.

### I75 FastCGI

- **Do**: a FastCGI handler with streamed bodies, pools and timeouts.
- **Done when**: tests against php-fpm pass.
- **Touches**: `akit-handler`.
- **Status**: done (2026-11-24); its PHP-FPM test (fit's `TestPHPFPM`) ran in I76 on the benchmark
  host, against PHP 8.4.28's FPM in the `php:8.4-fpm` image, and passed on epoll and io_uring.

### I76 M5 exit

- **Do**: the cache against nginx's `proxy_cache`; the WASM cost; converter samples; the M5 report.
- **Done when**: the roadmap's M5 exit criteria hold.
- **Status**: done (2026-11-25). The [M5 report](../bench/results/m5-report-2026-11-25.md), with
  *Where akit stands*: every criterion holds. The cache keeps what nginx's `proxy_cache` keeps at
  1.5 to 6.2 times its rate and makes one fetch for a stampede of 1,000 (`bench/stampede.sh`); fit's
  `headers` plugin, the same `.wasm` in both, costs akit 14.7 µs a request, bounded, twice fit's
  (akio API request A180); every directive fit's nginx samples hold is converted or listed (a probe
  test). See the progress log.

## 1.0

### I77 Fuzzing

- **Do**: fuzz targets for the config readers, the router, the proxy's header handling, the PROXY
  protocol and the cache; run in CI for a fixed time and longer on a schedule.
- **Done when**: every parser has a target and the corpus is checked in.
- **Touches**: `fuzz/` (a cargo-fuzz workspace of its own, a target for each parser), a `fuzzing`
  feature and module in each crate it fuzzes, `.github/workflows/ci.yml` and `fuzz.yml`. The PROXY
  protocol and ClientHello parsers are akio-mux's, fuzzed in akio; akit fuzzes what it reads with
  them.

### I78 Config reference and guides

- **Do**: the config reference generated from the code; getting started; migration from fit, nginx,
  Caddy and Traefik; all bilingual.
- **Done when**: every field in the model appears in the reference.
- **Status**: done (2026-11-26). [The config reference](reference/config.md), its tables generated
  by `tools/config-reference.py` from fit's schema and the fields akit-config reads, held to
  `model.rs` by `reference_matches_akit_config`; [the guides](guides/README.md), migration from fit,
  nginx, Caddy and Traefik among them; every config example in the docs run through `akit validate`
  by `crates/akit/tests/docs_examples.rs`. See the progress log.

### I79 v1 freeze and compatibility

- **Do**: the config schema and the Admin API frozen as v1, the same as fit's v1; a compatibility
  document saying what stays stable.
- **Done when**: the compatibility gate passes on every fit template with no unsupported field.
- **Status**: done (2026-11-26). [The policy](compatibility.md#v1-what-stays-stable), fit's v1 for
  what akit serves; the v1 surface frozen in `tests/compat/v1` and held by `tools/v1-freeze.py` (the
  config's) and `v1_surface_is_frozen` (the Admin API's), each failing on a change not marked as a
  compatible addition ([decision 029](decisions/029-v1-freeze.md)); the old names of fit's renamed
  fields read with fit's warning; `limits.max_header_bytes`, `max_conns`, `max_write_queue_bytes`
  and `engine` read ([decision 028](decisions/028-engine-on-akio.md)). Every fit template passes
  with no field refused (6 of 6, as before); fit-examples' gateway examples that still refuse a
  field wait for akio (I79b); the rest are the After-1.0 tracks'. See the progress log.

### I79b The gateway examples the gate still refuses

- **Do**: `limits.max_pending_bytes` on akio's budget across connections (A214), so fit-examples'
  `limits` and `proxy` are valid; a listener of `h2c` alone (A168), so `grpc` is; `limits.max_conns`
  counting accepted connections only (A215).
- **Done when**: no fit-examples config outside the After-1.0 tracks is refused (the gate's report
  lists only `bittorrent`, `console`, `llm`, `logging`, media, `streaming`, `sync`, `tunnel` and
  `webrtc` examples), each field marked with `make v1-bless`.

### I80 Security review readiness

- **Do**: a threat model; `cargo audit` and `cargo deny` clean; the scope of the external review (TLS
  handling, the Admin API, the plugin sandbox).
- **Done when**: the review can start.
- **Status**: done (2026-11-26). [The threat model](security/threat-model.md) (assets, trust
  boundaries, each attack with the code and tests that answer it, 15 known limitations with their
  plans), [the review's scope](security/review-scope.md) (TLS handling, the Admin API and dashboard,
  the plugin sandbox, request parsing and header handling with I77's fuzz targets, the sockmap path;
  akio's internals and what akit does not build out of scope), and [SECURITY.md](../SECURITY.md)
  (reporting, supported versions). `cargo deny check` and `cargo audit -D warnings` clean, run on
  every change and daily by `.github/workflows/security.yml` with `tools/release-deps.py`, which
  holds the release binary to akio alone ([decision 030](decisions/030-supply-chain-checks.md)).
  On-demand TLS's `https://` ask URL fixed: its client had no CAs. See the progress log.

### I80b Security hardening

- **Do**: the [threat model's known limitations](security/threat-model.md#known-limitations) that are
  akit's, with the external review's findings as they come:
  - L2: `GET /config`, `/versions/{n}` and `/config/effective` redact inline secrets, as fit's
    console shows `[redacted]`.
  - L3: a warning for secret and key files readable by group or others; the storage directory
    tightened to 0700 and synced after a rename.
  - L4: a warning when a token or password is sent in the clear to an address off loopback (ACME,
    Consul, etcd, Redis, Docker over `tcp://`, a kubeconfig's `http://` server or
    `insecure-skip-tls-verify`).
  - L6: the forward proxy's guide says that private ranges are reachable unless `deny` lists them,
    and that it has no authentication.
  - L7: symbolic links out of a `static` root decided against fit's behaviour.
  - L8: revocation of client certificates (CRLs) on akio-tls's options.
  - L9: a digest for WASM modules, proposed to fit first ([decision 002](decisions/002-config-compatibility.md)).
  - L12: akio's head and body timeouts read from fit's fields, if fit has them.
  - L13: a BREACH note in the compression part of the reference.
  - L14: `POST /cache/purge` tested without the token and with an `Origin`.
  - L15: an external review of akio-crypto, akio-tls, akio-http and akio-wasm asked of akio.
  The rest are elsewhere: L1 and L5 in the Console track, L6's access lists in the Access lists
  track, L10 with akio A24, L11 with I79b.
- **Done when**: every finding of the review is fixed or recorded as accepted with its reason, and
  each akit limitation above is closed or moved to the plan that will close it.
- **Status**: doing (2026-11-26): the limitations are done, the review's findings wait for the
  review ([decision 035](decisions/035-admin-api-redacts-secrets.md)).
  - Closed: **L2** (the Admin API answers inline secrets as `[redacted]` by fit's `secretName`
    rule, and keeps a secret a change sends back as `[redacted]`); **L3** (secret files open to
    others warned of; the certificate storage's root and the directories it writes into tightened
    to 0700, the directory synced after a rename); **L4** (credentials and keys sent in the clear off
    loopback warned of, the Kubernetes provider's in its log); **L6** (the reference's
    `forward_proxy`; there is no forward proxy guide); **L7** (links followed as fit's, documented
    and tested); **L12** (fit has no such field: closed as it is); **L13** (the note at
    `compress`); **L14** (`cache_purge_guarded`).
  - Moved: **L8** and **L9** to fit (decision 002): `tls.client_auth.crl_files` and the `wasm`
    middleware's `module_sha256` proposed in decision 035; akio-tls already has CRLs
    (`client_crls`), so neither needs akio. **L15** asked of akio as
    [A225](akio-api-requests.md#a225-an-external-security-review-of-akios-cryptography-tls-http-parsers-and-webassembly).
  - Left: the external review's findings (none yet). Done when they are fixed or accepted.

## After 1.0

Each track is broken into iterations when it starts, from fit's iterations of the same track
(their numbers in fit's [development plan](https://github.com/lesismal/fit/blob/main/docs/dev-plan.md)). The order
below is the planned order; tracks with no dependency between them may run in parallel.

| Order | Track | fit's iterations | First steps in akit |
| --- | --- | --- | --- |
| 1 | Logging: files, rotation and retention | I155–I157 | done: [I81–I83](#logging-files-rotation-and-retention), log files with time zones, rotation by size and time, retention |
| 2 | Access lists | I195 | [I85–I87](#access-lists): the lists, listeners and routes; services and SOCKS; the Admin API |
| 3 | Console and encrypted store | I104, I157's page | [I89–I93c](#console-and-encrypted-store): the console's logins, server and pages (the Logs page on I83's `/logs` among them), the Admin API over TLS, the encrypted store |
| 4 | Tunnel and LLM | I105–I107, I159–I162 | [I98–I109](#tunnel-and-llm): the roles in the config, link tokens, the roles in `akit run`; the tunnel's links over TCP, TLS, WebSocket and QUIC; the LLM mesh on `akio-ws`, its node, hub and proxy; the roles' pages |
| 5 | WebRTC | I87, I108–I111 | [I110–I114](#webrtc): the roles in the config; TURN on `akio-turn`; WHIP and WHEP on `akio-webrtc`; WHIP and WHEP proxied |
| 6 | Streaming and media auth | I115–I117 | [I120–I126](#streaming-and-media-auth): `media_auth` and `streaming` in the config, the policies and `akit media-token`, the streaming role on `akio-media` (its hub, RTMP, RTSP and SRT listeners, `httpflv`, `hls`, `stream_whip` and `stream_whep`), the media pages |
| 6 | Streaming and media auth | I115–I117 | the streaming role on `akio-media`; `media_auth` |
| 7 | Media library and channels | I119, I131–I139 | [I140–I149](#media-library-and-channels): `media_library` and its catalog on akio-media's MP4 reader, `vod`, media tokens' keys, signed playback URLs, channels and push targets, encrypted segments, the video site's pages, the console's pages |
| 8 | Cluster management | I140–I150, I153 | [I130–I139c](#cluster-management): the config, what a member needs, the manager and its members, the pages, groups, templates, rollouts with health gates, drift and alerts, roles, members behind NAT, metrics and the CLI; I153 with the AI assistant track |
| 9 | AI assistant | I124–I130, I152–I154 | [I160–I169](#ai-assistant): `admin.assistant` and the module `ai`, the model client, the chat and the read tools, proposals and the audit log, skills, Ask AI and migration, the MCP server, edits on the page, the media library's tools, the assistant across a cluster (fit's I153) |
| 10 | BitTorrent | I196–I210 | [I150–I159](#bittorrent): the roles in the config, the tracker and the client on `akio-bittorrent`, adding torrents, schedules and access, `bt_stream`, publishing, the Admin API and events, the pages, RSS |
| 11 | Sync | I163–I194, I211–I222 | [I170–I213](#sync): the pipeline core and checkpoints, then connectors by fit's order |
| 12 | Prefork and NUMA | planned in fit | dropped (2026-11-25): akit does not use prefork, and akio removed `akio-prefork`. Not planned. |
| 13 | P2P and VPN | I84–I103 | after fit's track is done |

### Logging: files, rotation and retention

fit's I155–I157 ([fit's decision 034](https://github.com/lesismal/fit/blob/main/docs/decisions/034-log-files.md)),
in three iterations ([decision 033](decisions/033-log-files.md)). The workbench's Logs page of fit's
I157 waits for the Console track; its Admin API comes here.

### I81 Log files: rotation by size and time, retention, compression

- **Do**: decision 033. akit-observe's file sink, as fit's `logs.Files` and `logs.File`: one sink a
  path, shared by every log writing there, a queue of 1 MiB written by a thread of its own, a write
  refused and counted past it, never waited for. Rotation before a write that would take the file
  past `max_bytes` (a buffer larger than that gets a file of its own) and at the first write in a
  later period of `interval`, counted from midnight in the log's zone, whichever comes first; the
  rotated file named `<path>.<yyyy-mm-ddThh-mm-ss.mmm>` in UTC, `-N` when taken, `.gz` once gzipped
  (akio-deflate, on a thread of the set's own, a queue of 16; a failure keeps the plain file).
  Retention at open, after each rotation and every ten minutes: older than `max_age`, past
  `max_files`, then the oldest past `max_total_bytes`; only names a rotation made, never the open
  file. No link or second hard link at a name is written, read or removed through. `rotate` read
  as fit's `config.Rotate` (defaults 1 GiB, 720h, 1 GiB, `compress` on; 0 a limit off; an interval
  under 1s, or over 24h and not whole days, refused); `access_log.rotate`, the access log's batches
  handed to the sink as they are; a reload changes the access log's file's rotation and zone in
  place.
- **Done when**: a file rotates at `max_bytes` and at each period boundary in a zone (a fake clock),
  every line whole in exactly one file; retention by age, number and total size, oldest first,
  sparing the open file and names the sink did not make; gzip whose text is the lines; links and
  hard links refused; a full queue refuses and counts; `akit run` rotates an access log and a
  reload changes its retention; the config's checks; the reference, the gate and the v1 freeze
  (`access_log.rotate` marked as additions).
- **Touches**: `akit-observe` (`files`), `akit-config` (`log`), `akit` (`run`), `tests/compat`,
  `docs/reference`.
- **fit**: `logs/file.go`, `config/rotate.go`, `observe/accesslog.go`; I155, I156.
- **Status**: done (2026-11-26). See the progress log.

### I82 akit's own log: fit's `log`

- **Do**: fit's `log` (`level`, `levels`, `output`, `format`, `time_zone`, `rotate`, `loggers`
  with their own `level`, `output`, `format` and `rotate`), as fit's `logs.Root`: fit's loggers
  (`server`, `admin`, `tls`, `provider`, `telemetry`, `access_log`, `plugin`, `fastcgi`, `engine`,
  and fit's other names, accepted), each message below its logger's level not formatted, written in
  fit's `line`, `text` or `json` in the log's zone, debug and info to standard output and the rest
  to standard error when no output is set, a file through I81's sink. What akit's crates say about
  themselves (certificates, providers, telemetry, FastCGI's stderr, the sink's failures) goes
  through their loggers; akio's records (akio-log) through `engine`. A file shared with the access
  log is one sink; fit's checks: an unknown logger, a level set twice, two `rotate`s or two zones
  for one file, an unknown zone. `akit run` warns of a file output with no `rotate`.
- **Done when**: every format of every logger in the chosen zone; levels filter before formatting;
  a logger's file of its own rotates; the access log and a logger on one path share a sink and each
  line is whole; fit's `logging` example passes the gate; the config's checks; the reference.
- **Touches**: `akit-observe` (`logger`), `akit-config` (`log`), `akit`, the crates that wrote to
  standard error, `tests/compat`, `docs/reference`.
- **fit**: `logs/logs.go`, `config/log.go`; I155, I156.
- **Status**: done (2026-11-26). See the progress log.

### I83 Log files on reload, and the Admin API's `/logs`

- **Do**: a reload changes `log`'s levels, `time_zone` and every file's `rotate` in place, as fit's
  `Root.SetConfig`; a changed path or format is warned of as taking a restart. The Admin API's
  `GET /logs` (each file output of `log` and the access log: path, loggers, format, zone, `rotate`
  with its defaults, the current and rotated files with sizes and times, bounded, the lines dropped
  and the last error), `POST /logs/rotate` and `POST /logs/cleanup` (`dry_run`), a path not one of
  the running config's outputs refused, run on the sink's thread, never on an I/O thread; marked as
  v1 additions.
- **Done when**: a reload changes levels, zone and retention without a restart; a path or format
  change is warned of; the three endpoints with their bounds and refusals; the reference.
- **Touches**: `akit-observe`, `akit-admin`, `akit`, `tests/compat/v1`, `docs/reference`.
- **fit**: `admin/logs.go`, `logs.Root.SetConfig`; I155–I157.
- **Status**: done (2026-11-26). See the progress log. The track is done; fit's workbench Logs
  page waits for the Console track.

### Access lists

fit's iteration I195 (its [development plan](https://github.com/lesismal/fit/blob/main/docs/dev-plan.md),
its package `access` and [reference](https://github.com/lesismal/fit/blob/main/docs/reference/config.md)):
allow lists (whitelists) and deny lists (blacklists) of client addresses, a global `access` and one
on each listener, route and service and on the Admin API. Of the lists that apply, the most specific
that has a say decides: a route's, then its listener's, then the global one; a service's, then its
listener's, then the global one; the Admin API's, then the global one. Where the policy is known
when a connection is accepted, akio's accept filter (A3) refuses it then; where it is known only
later (a route or service with a list of its own, a PROXY header naming the client), the request is
answered 403 or the connection closed once its service is known. fit's roles (`streaming`,
`webrtc`, `tunnel`, `llm`, `bittorrent`) and its console take their `access` with their tracks.

### I85 Access lists I: the lists, listeners and routes

- **Do**: a crate `akit-access`, fit's package `access`: inline entries and list files (addresses
  and prefixes, ranges, eMule `ipfilter.dat` and PeerGuardian `.p2p` lines, at most 64 MiB a file)
  compiled into sorted, merged ranges of each family, looked up by binary search; a policy of the
  lists that apply, the most specific first. `access` read at the top level, on listeners and on
  routes, with fit's checks. The graph compiles each listener's policies as fit's `compileAccess`
  does: akio's accept filter (A3) when the listener's own list and the global one are all there is,
  set again by every reload on the listener it keeps, without binding anew; each HTTP request
  checked, and answered `403 forbidden` when refused, when a route of the listener has a list of its
  own or the listener takes PROXY headers. HTTP/3 has no accept filter in akio (A220): its requests
  are checked one by one. List files are read when the config is compiled, a file that cannot be
  read failing it, and watched with the certificate files (`-watch-certs`).
- **Done when**: fit's `access` tests (`TestPolicyLayers`, `TestChainEmpty`,
  `TestDenyBeatsAllowInOneList`, `TestEdges`, `TestSetAgainstLinear`, `TestFiles`,
  `TestCompileErrors`, `TestRangeOf`, `TestParseLine`, `TestP2PAndDATFiles`,
  `TestRangesAgainstLinear`) and `listener/access_test.go`'s HTTP ones (`TestAccessRefusedAtAccept`,
  `TestAccessRoute`, `TestAccessFollowsReload`, `TestAccessProxyProtocol`) pass ported, on epoll
  and io_uring, with HTTP/3 refused per request; the fields read, marked with `make v1-bless`.
- **Touches**: `akit-access` (new), `akit-config`, `akit-runtime`, `akit-listener`, `tests/compat`.
- **Read**: akio's `Listener::filter`, `Engine::set_listener_filter` (ADR-099).
- **fit**: `access`, `config` (`Access`, its `check`), `runtime/graph.go` (`compileAccess`),
  `listener` (I195).
- **Status**: done (2026-11-26). akit-access ([decision 034](decisions/034-access-lists.md)); `access`
  read at the top level, on listeners and on routes; at accept by akio's filter, swapped by each
  reload, or per request (403); HTTP/3 per request until akio's A220, at akio's filter on its UDP
  socket since (2026-11-27); list files watched with the certificates. A `udp` listener and a `tcp`
  one taking PROXY headers wait for I86. See the progress log.

### I86 Access lists II: services and the forward proxy

- **Do**: `services[].access`. A `tcp` listener of one service without `server_names`, on a port
  of its own and without PROXY headers, decided at accept by that service's policy; one whose
  services pick by server name, that shares its port with HTTP or SOCKS, or that takes PROXY headers
  decided by akit-l4's entry once it knows the service, the connection closed when refused; `udp`
  sessions refused as they open (akio filters no datagrams yet, A220: a refused client's datagram
  opens a session that is closed at once); the `socks` forward proxy checking its clients at their
  request where the listener decides later, as fit's `SOCKSAccess`.
- **Done when**: fit's `TestAccessService` passes ported (a `tcp` listener, and one shared with
  HTTP, the service overriding the global list both ways), with a `udp` service, a service picked
  by server name and SOCKS on a shared port; on epoll and io_uring.
- **Touches**: `akit-config`, `akit-runtime`, `akit-l4`, `akit-listener`, `tests/compat`.
- **fit**: `l4/entry.go` (`SetAccess`, `CheckAccess`), `l4/forward.go` (`NewSOCKS`), I195.
- **Status**: done (2026-11-26). `services[].access`; a lone service's `tcp` listener at accept,
  others by akit-l4's entry once it knows the service, PROXY-header listeners included; `udp`
  sessions closed as they open until akio's A220, their datagrams dropped at akio's filter since
  (2026-11-27); SOCKS clients at their request. See the progress log.

### I87 Access lists III: the Admin API and the reference

- **Do**: `admin.access`, decided before the global list, which applies to the Admin API (and the
  dashboard it serves) too; at accept, set again by every config applied though the rest of `admin`
  takes a restart; refused with an Admin API on a Unix socket, whose peers have no address and are
  never checked. The config reference's chapter on access lists, from fit's `schema/doc/access.md`:
  how the lists combine, where each is decided, the list files' formats, the CA's validation
  servers an allow list must serve for ACME's HTTP-01 and TLS-ALPN-01. Decision 034 for where akit
  decides differently from fit.
- **Done when**: fit's `admin/access_test.go` (`TestAdminAccess`, `TestAdminAccessFile`,
  `TestAdminAccessUnixSocket`) passes ported; the reference's examples pass `akit validate`.
- **Touches**: `akit-config`, `akit-admin`, `akit`, `docs/reference`, `docs/decisions`.
- **fit**: `admin/server.go` (`accessListener`), `admin/configs.go` (`setAccess`),
  `config/validate.go`, `schema/doc/access.md`.
- **Status**: done (2026-11-26). `admin.access` at accept, set again by every config applied;
  refused on a Unix socket; the reference's chapter, the Admin API's guide and decision 034 cover
  the whole track. The roles' and consoles' `access` come with their tracks. See the progress log.

### Console and encrypted store

fit's I104 ([fit's decision 027](https://github.com/lesismal/fit/blob/main/docs/decisions/027-console-and-store.md),
its [console guide](https://github.com/lesismal/fit/blob/main/docs/console.md)) and the workbench's
Logs page of its I157, on I83's `/logs`, in six iterations ([decision 036](decisions/036-console.md)), I94 split from I92,
I93b and I93c from I93.
`admin.console` is a server of its own, beside the Admin API, whose endpoints it calls in process
behind logins of its own; it serves fit's workbench pages as fit ships them. `admin.store` keeps the
config sealed in fit's `fitstore` format. The threat model's L1 (no Admin API over TLS, no remote
access) is closed by the console over TLS (I90) and the Admin API over TLS (I92); L5 (keys stored
unencrypted) is revisited here and stays accepted: fit's store holds the config and the console's
users, not the certificate storage, which akit shares with fit (I62). The console needs no store:
without one it changes the running config as the Admin API does, and password changes are refused.

### I89 Console I: `admin.console` and its logins

- **Do**: `admin.console` read as fit's `config.Console`: `address` (127.0.0.1:2020), `cert_file`
  and `key_file` (together; an address off loopback needs both), `users` (at least one, each a
  `username` and a bcrypt `password_hash`, no name twice), `session_timeout` (30m),
  `session_lifetime` (12h), `max_sessions` (64), `max_conns` (32), `access` (I85's lists);
  `mptcp` refused as not supported yet. A config with only `admin` and no listener or route is
  valid, as fit's with only its console. The logins, as fit's package `login`: a name that is no
  user's checked against a dummy hash, at most two checks at once; 5 failures from an address (an
  IPv6 /64) in 15 minutes lock it out for 15 minutes, doubled for each further lockout up to an
  hour, one check from an address at a time, 4,096 addresses kept; 10 failures in a row as a user
  slow its checks from 2 seconds, doubled, up to 5 minutes; sessions of 32 random bytes kept by
  their SHA-256, ended after `session_timeout` idle, `session_lifetime` in all, at logout or as
  the oldest past `max_sessions`; a CSRF token a session, compared in constant time. `akit
  hash-password` (`-cost`, 10): a bcrypt hash of the first line of standard input, asked twice from
  a terminal.
- **Done when**: fit's `login` tests pass ported, with a fake clock (`TestKey`, `TestCheck`,
  `TestSessions`, `TestLockout`, `TestAdmitOneAtATime`, `TestAdmitAttack`, `TestAdmitFullTable`,
  `TestUserBackoff`, `TestUserBackoffQuiet`, `TestAddressBackoff`, `TestAdmitForgetsQuiet`,
  `TestEndUnknown`, `TestCookieName`, `TestUsersAndPasswords`, `TestEndUserSessions`); the config's checks as fit's `checkConsole`;
  `hash-password` hashes that verify; the fields marked with `make v1-bless`.
- **Touches**: `akit-config`, `akit-admin` (`console/login`), `akit` (`hash-password`),
  `tests/compat`, `docs/reference`.
- **fit**: `config/config.go` (`Console`), `config/validate.go` (`checkConsole`), `login`,
  `cli` (`hash-password`); I104.
- **Status**: done (2026-11-26). The terminal's echo stayed on until akio's A233; raw mode and a
  `*` a character since (2026-11-27), as fit's. See the progress log.

### I90 Console II: the console's server

- **Do**: the console on an akio engine of its own, one I/O thread, as the Admin API (decision
  006), HTTP/1.1, over TLS from `cert_file` and `key_file` (TLS 1.2 or later); `max_conns` at
  accept; `admin.console.access`, then the global `access`, at accept, set again by every config
  applied, though the rest of `admin.console` takes a restart. fit's endpoints: `POST /api/login`
  (JSON, 4 KiB at most; checked on a bounded pool of its own, 1 thread and 16 waiting, then 503;
  429 with `Retry-After` and `retry_after` for a lockout), `POST /api/logout`, `GET /api/session`,
  `GET /api/workbench` (the user and the module `admin`), `/api/m/admin/<path>`: the Admin API's
  endpoints, called in process behind the session instead of the token, its configs applied as
  source `console`; `GET /api/m/admin/users`, `POST /api/m/admin/account/password` and
  `POST /api/m/admin/users/password` (409 without a store: I93). The session's cookie
  (`fit_console_<port>`, `HttpOnly`, `SameSite=Strict`, `Secure` over TLS; `akit_console_<port>`
  since I97), `X-Fit-Csrf` (`X-Akit-Csrf` since I97) on every
  request but a read, an `Origin` that is not the console's refused, fit's headers
  (Content-Security-Policy, `X-Frame-Options`, `Referrer-Policy`, `nosniff`, HSTS over TLS,
  `Cache-Control: no-store` on the API). The `admin` logger: who logged in and from where, each
  failure, each logout, each change a user made with the version it applied. `akit run` starts it
  with the Admin API.
- **Done when**: fit's `admin/console_test.go` (`TestConsoleLoginAndEdit`, `TestConsoleLoginRefused`,
  `TestConsoleSessions`, `TestConsoleFailureTableBounded`) and the cases of `app/console`'s tests
  that need neither the pages nor the store (`TestConsoleTLS`, `TestConsoleLoginQueue`, CSRF, other
  origins, the headers) pass ported; access at accept and after a reload; a config changed through
  the console runs and is logged; on epoll and io_uring.
- **Touches**: `akit-admin` (`console`), `akit` (`run`), `docs/guides`.
- **Read**: akio's `Pool` (A117), `Context::req_mut`, `Detached`.
- **fit**: `app/console`, `admin/console.go`, `login`; I104.
- **Status**: done (2026-11-26). Connections bounded as the Admin API's until akio's A232, by fit's
  rules since (2026-11-27). See
  the progress log.

### I91 Console III: the pages

- **Do**: fit's workbench (`app/workbench/web`, Apache-2.0, plain HTML, CSS and JavaScript with no
  build step) copied unchanged at the fit commit the gate pins, by a script, with its licence, and
  built into akit and served from memory as fit embeds it ([decision 036](decisions/036-console.md));
  `GET /api/m/admin/schema`, fit's `fit.schema.json` the gate pins. The raw editors and the transfer
  page, as Admin API endpoints the console calls: `POST /config/render` and `POST /config/parse`
  (`.conf`, `.yaml`, `.json`), `PUT /config/text` (`?members=`), `POST /config/export` and
  `POST /config/import` in the text formats (the `store` format waits for I93); marked as v1
  additions. The Logs page of fit's I157 through I83's `/logs`, `/logs/rotate` and `/logs/cleanup`,
  each action in the `admin` logger.
- **Done when**: the pages load in a browser, log in, read and save the config (a form edit, the
  JSON page, a `.conf` tab), roll back a version, and list, rotate and clean up the log files;
  fit's `admin/text_test.go` (`TestTextRenderParse`, `TestTextParseErrors`, `TestTextPartSave`,
  `TestTextWholeConfig`) and `transfer_test.go`'s cases for the text formats pass ported; the
  files served are fit's byte for byte.
- **Touches**: `akit-admin` (`console`, `text`), `tools`, `tests/compat/v1`, `docs/guides`.
- **fit**: `app/workbench`, `admin/check.go` (`renderText`, `parseText`, `putText`),
  `admin/transfer.go`; I104, I157.
- **Status**: done (2026-11-26). The pages are fit's, with its menus of features akit does not run
  yet (decision 036); unchanged until I97, which renamed fit's names in them (decision 037). See the
  progress log.

### I92 The Admin API over TLS, off loopback

- **Do**: `admin.cert_file`, `key_file` and `client_ca_file`, as fit's `checkAdminAddress`: the API
  served over TLS (1.2 or later), client certificates asked for and verified against
  `client_ca_file`; an address off loopback allowed with a token and TLS, refused without them;
  none of them with a Unix socket. The threat model's L1 closed.
- **Done when**: fit's `admin/tls_test.go` passes ported (`TestTLS`, `TestTLSClientCA`,
  `TestTLSStartErrors`; `TestTLSReload` moved to I94), and off loopback with and without a
  token; the fields marked with `make v1-bless`.
- **Touches**: `akit-config`, `akit-admin`, `docs/reference`, `docs/security`.
- **fit**: `admin/server.go`, `admin/tls.go`, `config/validate.go` (`checkAdminAddress`).
- **Status**: done (2026-11-26). The certificate files are read when akit starts; reading them
  again when they change is I94. See the progress log.

### I93 The encrypted store I: the format, `admin.store` and `akit store`

- **Do**: fit's `admin/store` byte for byte, as `akit_admin::store`: the `fitstore` format (a
  59-byte header, Argon2id's settings and salt, the payload sealed with XChaCha20-Poly1305, the
  header its additional data; versions 1 to 3 read, the sections fit keeps there kept as they
  are; the bounds on Argon2id's cost a file, and an imported file, may ask for), writes sealed
  with a new nonce, 0600, synced and renamed, exports sealed with a password of their own;
  `admin.store` (`path`, exactly one of `password`, `password_file`, `password_env`) read and
  checked as fit's; `akit store export` and `akit store import`, as fit's `fit store`.
- **Done when**: fit's `admin/store` tests pass ported; a store fit wrote (every version, fit's
  own Argon2id settings, an export) opens in akit, and one akit wrote opens in fit, both checked
  with fit's own code; `store export` and `import` round-trip.
- **Touches**: `akit-admin` (`store`), `akit-config`, `akit` (`store`), `tests/compat`, `docs`.
- **Read**: akio-crypto's `kdf::argon2id` ([A230](akio-api-requests.md#a230-argon2id-in-akio-crypto))
  and `chacha::XChaCha20Poly1305` ([A231](akio-api-requests.md#a231-xchacha20-poly1305-in-akio-crypto)).
- **fit**: `admin/store`, `cli/store.go`, `config` (`Store`, `checkStore`); I104.
- **Status**: done (2026-11-27), split from I93b and I93c: `akit run` refuses `admin.store` until
  I93b keeps the config in it. See the progress log.

### I93b The encrypted store II: `akit run` keeps the config in it

- **Do**: as fit's `cli/run.go`, `admin/bootstrap.go` and `admin/configs.go`: the store as the base
  config akit runs from, merged onto the config files at each start (its values winning) and
  written back, seeded from them when it does not exist; `admin` put in from the bootstrap file,
  never kept, shown or taken from a config sent while there is a store; every config applied
  (Admin API, console, rollback, SIGHUP, providers' base) written to it, one that cannot be
  written applied and said unsaved; SIGHUP reading it again; `-watch` refused with a store; the
  console's password changes (`POST /api/m/admin/account/password`, `/users/password`, which
  answer 409 without a store) kept in it, its users overriding the bootstrap file's; the Admin
  API's `/config/export` and `/config/import` with the `store` format (a password of their own or
  the running store's key, an import bounded as fit's `Unseal`). The key derived once, on the
  control thread at start; writes on the control thread.
- **Done when**: fit's `cli` store tests and `admin`'s store and transfer tests pass ported; a
  config changed in the console runs, is in the store and survives a restart; a wrong password or
  a changed byte stops akit from starting.
- **Touches**: `akit-admin` (`configs`, `console`, `server`), `akit` (`run`), `docs`.
- **fit**: `cli/run.go`, `cli/store.go`, `admin/bootstrap.go`, `admin/configs.go`,
  `admin/transfer.go`, `admin/console.go`; I104.
- **Status**: done (2026-11-27), with I93c. Key derivations for the Admin API's `store` exports and
  imports run on its pool, one at a time, an export with a password of its own too (fit bounds
  imports only); a password change is hashed and kept on the console's login pool. fit's
  `TestStoreCommand` case of `{"listeners": []}` is left out: akit takes an empty list of
  listeners. Besides fit's code writing and reading the stores (`tests/fitstore`), fit's binary and
  akit's run in turn from one store when `AKIT_FIT_BIN` names fit's. See the progress log.

### I93c The encrypted store III: `akit run -admin` and the store beside the config

- **Do**: as fit's 2026-11-04 changes to its decision 027: `-c` naming one `.store` file, used as
  the store; without `admin.store`, a store beside the config files (`site.yaml` gives
  `site.store`) used once it exists, its password an environment variable or a key file beside it
  (`<store>.key`, made 0600 and random when neither exists); `akit run -admin`: `admin` and
  `admin.console` with their defaults where the config leaves them out, the config kept in a
  store, and with no console user the user `admin` with the temporary password `admin`, to be
  changed within `-timeout`, a session with it limited to changing it.
- **Done when**: fit's `run -admin` tests pass ported.
- **Touches**: `akit` (`run`, `store`), `akit-admin` (`console`), `docs`.
- **fit**: `cli/run.go`, `cli/store.go`, `admin/bootstrap.go` (`WithDefaultConsole`); I104.
- **Status**: done (2026-11-27), with I93b. fit's names renamed as decision 037 renames them:
  `AKIT_STORE_PASSWORD`, `akit.store` with no config file; the key file `<store>.key` as fit's, so
  that fit and akit share a store and its key. See the progress log.

### I94 The Admin API's and the console's certificates read again when they change

- **Do**: as fit's `admin/tls.go`: the files of `admin.cert_file`, `key_file`, `client_ca_file` and
  `admin.console.cert_file`, `key_file` read again when they change (`-watch-certs`, akit's
  certificate watcher), the new certificate served to new connections without a restart, a file
  that fails to load logged and the old one kept.
- **Done when**: fit's `TestTLSReload` passes ported, for the API and the console.
- **Touches**: `akit-admin`, `akit` (`run`).
- **fit**: `admin/tls.go`.
- **Status**: done (2026-11-27), before I93, which I94 does not need. The files are looked at on the control thread (`-watch-certs`, every
  `-watch-interval`, and SIGHUP), not at the handshake as fit's (rule 1); the console's
  certificate is read again too, which fit's is not. See the progress log.

### akit's names

Not a track of fit's: the maintainer's decision that akit's external names are akit's
([decision 037](decisions/037-akit-names.md)), before akit's first release.

### I97 akit's names

- **Do**: every external name that says "fit" says "akit", with no alias: the Admin API's
  `Akit-Config-Version` and `Akit-Dry-Run`, the `Akit-Error` trailer, the console's
  `akit_console_<port>` and `X-Akit-Csrf`, the export's `akit-*` file names, the metrics `akit_*`,
  the OTLP scope and span attributes, `Cache-Status`'s `akit`, the WebAssembly ABI
  (`akit_on_request`, module `akit`), the nine defaults that name the gateway, the Ingress
  annotations `akit.lesismal.github.io/*`, `jwt`'s realm, the default config file `akit.json`,
  `adapt`'s format `akit`. The console's pages renamed by `tools/console-pages.py`'s deterministic
  list, checked by `make compat-check`; the WebAssembly test plugin rebuilt from fit's with the
  ABI's names renamed (`tools/plugin-guest.sh`); the v1 baselines written again; every doc.
- **Done when**: no external name says "fit" (the grep of decision 037's report); fit's names are
  refused (a fit-built plugin, the old header and cookie unread); the pages work in a browser
  against akit's server; the gate, the v1 check and the workspace pass on macOS, epoll and
  io_uring.
- **Touches**: every crate with a name, `tools`, `tests/compat/v1`, `bench`, `deploy`, `docs`.
- **Status**: done (2026-11-26). See the progress log.

### Tunnel and LLM

fit's I105–I107 and I159–I162 (its [tunnel](https://github.com/lesismal/fit/blob/main/docs/tunnel.md)
and [LLM](https://github.com/lesismal/fit/blob/main/docs/llm.md) guides, its decisions 028 and 035,
and its packages `tunnel`, `llm`, `internal/linktoken`, `config/tunnel.go` and `config/llm.go`), in
twelve iterations ([decision 038](decisions/038-tunnel-and-llm.md)). Six roles of the config:
`tunnel.hub`, `tunnel.node` and `tunnel.proxy` reach TCP services behind NAT through a hub;
`llm.hub`, `llm.node` and `llm.proxy` share AI models among machines and serve their APIs to agents.
They run on the listeners' akio engine beside the gateway's routes, or without any, on akio's TCP,
TLS, WebSocket (`akio-ws`), QUIC (`akio-quic`) and HTTP clients. Every external name akit shows is
akit's (decision 037: the tokens `akitt1.`, `X-Akit-Node`, the files akit writes); the wire
protocols' constants (ALPN, HKDF and HMAC labels, method names) are fit's, so that akit's roles
link with fit's (decision 038).

### I98 Tunnel and LLM I: `tunnel` and `llm` in the config

- **Do**: the six members read as strictly as the rest, with fit's fields, defaults, bounds and
  checks (`config/tunnel.go`, `config/llm.go`): the hub's `listeners`, `quic`, `console_socket`
  and bounds; nodes' and proxies' `hubs` with their endpoints (`tls://`, `wss://`, `quic://`,
  `tcp://`, `ws://`; a query, fragment or user refused), `pin` (its old name `quic_pin` read with a
  warning), `ca_file` and `quic_insecure`; `services`, `forwards` and `web_proxies`; the LLM roles'
  `id`, `name`, `listen`, `peers`, `limits`, `tokens`, a node's `models`, `settings` and `proxy`,
  a proxy's `api` and `api_keys`; each role's `access` and `console`. TLS off loopback, as fit's
  I160 refuses: a `tcp` or `ws` listener or endpoint off loopback without `body_password`,
  `quic_insecure` off loopback without it, an LLM listener or peer off loopback without TLS.
  `akit run` refuses a config with a role until the role's iteration runs it.
- **Done when**: fit's `config/tunnel_test.go`, `llm_test.go` and `roles_test.go` cases pass ported;
  fit-examples' `tunnel-*` and `llm-*` pass the gate; the reference lists every field; the v1
  freeze marks them as additions.
- **Touches**: `akit-config` (`tunnel`, `llm`), `akit`, `tests/compat`, `docs/reference`.
- **fit**: `config/tunnel.go`, `config/llm.go`, `config/linktoken.go`; I105, I159, I160.
- **Status**: done (2026-11-27). See the progress log.

### I99 Link tokens

- **Do**: decision 035 of fit's, as `internal/linktoken`, in a new crate `akit-roles`: a token
  `akitt1.<id>.<secret>` (16 hex digits, 256 random bits), its client, stored, server and body
  keys, the dialer's and the listener's proofs over a transcript of both nonces and the direction;
  the registry of a listener's tokens (members bound to the token they first registered with,
  expiry, last use, the links using each, at most 1,024 tokens and 256 members a token); the
  management the pages, the Admin API and the CLI share (issue, change the expiry, revoke, bind),
  as edits of a member's token list. The Admin API's `/tokens` and `akit token` come with the host
  that runs the roles (I100).
- **Done when**: fit's `linktoken_test.go` passes ported, and fit's own vectors byte for byte (a
  fit token's secret makes the same hash, body key and proofs).
- **Touches**: `akit-roles` (new, `linktoken`).
- **fit**: `internal/linktoken`; I159.
- **Status**: done (2026-11-27). See the progress log.

### I100 The roles in `akit run`

- **Do**: as fit's `app` (I105): a host that starts, moves and stops each role on every config
  applied after the listeners, a role's failure a warning; the roles' bindings added to the
  listeners' akio engine (a role's own engine nowhere), with its `access` set again on every
  apply; one address, one server (fit's I162): every address the config listens on, the roles'
  among them, normalized and checked once, the later of two refused with the earlier named. The
  Admin API's `GET /tokens`, `GET` and `POST /tokens/{member}`, `PATCH` and `DELETE
  /tokens/{member}/{id}` (fit's `admin/tokens.go`), each change an edit of the member applied as
  any config and logged to the `admin` logger, and `akit token create|list|expiry|revoke`, which
  calls them (fit's `cli/token.go`).
- **Done when**: a config starts, moves and stops a role (a stub role in the tests); a role's
  failure is a warning and the gateway runs; fit's `bindings_test.go` clashes are refused; a token
  is issued, listed, changed and revoked through the Admin API and the CLI, shown once and kept as
  a hash; the v1 freeze marks the endpoints as additions.
- **Touches**: `akit-roles`, `akit-config`, `akit-admin`, `akit`, `tests/compat/v1`.
- **fit**: `app/app.go`, `config/bindings.go`, `internal/bindcheck`, `admin/tokens.go`,
  `cli/token.go`; I105, I159, I162.
- **Status**: done (2026-11-27). See the progress log.

### I101 Tunnel I: links, registration and tunnels over TCP

- **Do**: fit's link protocol (`tunnel/internal/proto`, `link`, `bodycrypt`), byte for byte: the
  frames, the hello of versions 3 and 4, registration with a token and with the deprecated shared
  password, both proven both ways, `body_password`'s sealed frames; the hub (peers, links, routing a
  tunnel to the node it names and passing its frames), the node (its `services`, the only addresses
  it dials) and the proxy (`forwards`, a local listener each, tunnels spread over its hubs); each
  tunnel's 4 MiB window with `hold_reads` and `on_drain` on both TCP ends, checked by the hub; the
  roles' bounds and timeouts. Over `tcp://`.
- **Done when**: fit's `tunnel/e2e_test.go` cases over TCP pass ported (large transfers, slow
  services and proxies, cut connections, sealed and plain, a token of each role, a member's ID
  bound to its token, a forged or replayed proof refused).
- **Touches**: `akit-tunnel` (new), `akit`.
- **fit**: `tunnel/hub`, `tunnel/node`, `tunnel/proxy`, `tunnel/internal/{proto,link,bodycrypt,
  tunnel,uplink,common}`; I106, I159.
- **Status**: done (2026-11-27). See the progress log.

### I102 Tunnel II: TLS links and the hub's certificate

- **Do**: `tls://` links (akio-tls, TLS 1.3, ALPN `fit-tunnel`, no session resumed); a hub's
  certificate per listener (`cert_file` and `key_file`, read when the member is applied) or its
  own self-signed one, made once and kept beside the config (`akit.tunnel.hub.pem`, 0600) or
  given in `quic.cert` and `quic.key`, its fingerprint logged; a node's or proxy's `pin`,
  `ca_file` or the system's roots, given to the dial, never read from the address. The pin is
  checked once the handshake is done and before the link sends a byte (akio API request A235
  asks akio-tls to check a pinned certificate in the handshake).
- **Done when**: the e2e tests over TLS pass with a pin and with `ca_file`; a wrong pin opens
  nothing; a hub started again keeps its fingerprint; a fit hub and akit's node and proxy, and the
  other way round, link over TLS with a pin.
- **Touches**: `akit-tunnel` (`tls`, `hub`, `uplink`, `link`).
- **fit**: `tunnel/internal/transport/tls.go`, `internal/certpin`; I106, I160.
- **Status**: done (2026-11-27). See the progress log.

### I102b Tunnel II b: QUIC links

- **Do**: `quic://` links (akio-quic on a UDP socket bound on the listeners' engine at run time,
  ALPN `fit-tunnel`, one bidirectional stream per connection opened with fit's version byte,
  `idle_timeout` and `keep_alive`, the hub's links and handshakes bounding its connections); the
  stream's send buffer the link's high water, what passes it queued by the link's wire up to
  24 MiB and sent on akio-quic's `on_stream_writable`; `quic_insecure`; the pin checked as the
  TLS links' (A235).
- **Done when**: the e2e tests over QUIC pass (a pin, `quic_insecure`, a wrong pin opening
  nothing, transfers past the stream's buffer, several tunnels at once); a fit hub and akit's node
  and proxy, and the other way round, link over QUIC with a pin.
- **Touches**: `akit-tunnel` (`quic`, `hub`, `uplink`).
- **fit**: `tunnel/internal/transport/quic`; I106, I160.
- **Status**: done (2026-11-27). See the progress log.

### I102c Tunnel II c: WebSocket links

- **Do**: `wss://` and `ws://` links (akio-ws: a hub's `/tunnel` by default, 404 for another
  path, a handshake bounded by 10 s, the link's bytes in binary messages of at most 1 MiB).
- **Waits on**: akio API request A236 (a WebSocket's reads held and its drain heard): without
  them a WebSocket link can neither hold the peer nor resume its feeders (rules 8 and 9). Done
  (akio `6151f5c5`).
- **Done when**: the e2e tests over WebSocket and WebSocket over TLS pass, and against fit's hub,
  node and proxy.
- **Touches**: `akit-tunnel`.
- **fit**: `tunnel/internal/transport/ws`; I106, I160.
- **Status**: done (2026-11-27). See the progress log. The hub's QUIC handshake bounds and a
  listener's certificate read again moved to I102d.

### I102d Tunnel II d: the hub's QUIC handshake bounds; certificates read again

- **Do**: the hub's QUIC handshake bounds (`handshake_timeout`, `max_handshakes` with a Retry past
  half, as fit's), which akio-quic's server does not take yet (a request to write: its Retry is
  its own, under load, and a handshake is bounded by the idle timeout); a listener's certificate
  (and the hub's own) read again when its files change.
- **Done when**: a QUIC handshake that stalls is closed at `handshake_timeout`; past half of
  `max_handshakes` new peers are asked to Retry; a listener's renewed certificate is served
  without a restart.
- **Touches**: `akit-tunnel`; akio-quic.
- **fit**: `tunnel/internal/transport/quic`, `tunnel/hub`; I160.
- **Status**: done (2026-11-27). See the progress log. The hub's QUIC listeners on akio's A245
  (`handshake_timeout`, `max_handshakes`); the tunnel hub's listeners' certificates read again
  (`tls`, `wss`, `quic`, and the hub's own kept file). The LLM mesh listener's certificate read
  again is left to the LLM track, whose roles another change was editing (decision row 44).

### I103 Tunnel III: the hub's calls and status, token expiry

- **Do**: the hub's calls (query a node, set its services where `allow_hub_services` lets it, kick
  a peer, close a tunnel) and its status, as fit's pages read them, through a handle the role
  gives its pages (`Role::api`, `akit_tunnel::hub::HubApi`); tokens' expiry closing their links at
  their expiry, and revocation at once; `password_peers`.
- **Done when**: fit's hub and token tests pass ported (expiry, the shared password listed); the
  calls work against a node and a proxy linked to the hub.
- **Touches**: `akit-tunnel`, `akit-roles`.
- **fit**: `tunnel/hub/api.go`, `hub.go`'s calls.
- **Status**: done (2026-11-27). See the progress log. The console socket and web proxies moved to
  I103b.

### I103b Tunnel III b: the console socket and web proxies

- **Do**: the hub's `console_socket` (its sealed WebSocket, fit's `wscrypt`: PBKDF2, HKDF, AES-GCM
  each way; `max_conns`, a quarter of them at most unproven from one address, the 10 s proof; each
  WebSocket a TCP connection to the hub's console, both ways paced) and a proxy's `web_proxies`
  (a local listener, each connection a WebSocket of its own to a hub's socket).
- **Done when**: fit's `socket_test.go` and `webproxy_test.go` pass ported; a web proxy serves a
  hub's console through its socket, against fit's hub and proxy both ways.
- **Touches**: `akit-tunnel`.
- **fit**: `tunnel/hub/socket.go`, `tunnel/proxy/webproxy.go`, `tunnel/internal/wscrypt`. The
  console the socket carries is the hub's pages (I109).
- **Status**: done (2026-11-27). See the progress log. `akit run` refused the roles' `console`, and
  so the hub's `console_socket`, until I109 served the hub's pages the socket carries.

### I104 LLM I: the mesh

- **Do**: fit's `llm/internal/wire` and `mesh`: frames (types, flags, gzip at 1 KiB, 16 MiB at
  most), sessions with odd and even stream IDs, requests, pushes in order (1,024 waiting),
  streams with a 256 KiB window each way; the handshake with a token or a role's password, both
  sides proven; hello and the roles' rules; pools by peer ID, dial backoff, the heartbeat, the slow
  timeout and drain; over akio-ws, `ws://` on loopback and `wss://` with `pin` or `ca_file`; at
  most 256 links not authenticated, 16 from one address.
- **Waits on**: akio API request A236, as I102c: the mesh's links are WebSockets (on akio's main and
  pinned since `6151f5c5`).
- **Done when**: fit's `wire` and `mesh` tests pass ported (credit, a slow reader holding its own
  stream only, cancel, idle, ping and slow timeout, drain, hello refusals, tokens and passwords).
- **Touches**: `akit-llm` (new).
- **fit**: `llm/internal/wire`, `llm/internal/mesh`, `llm/internal/role`; I107, I159, I160.
- **Status**: done (2026-11-27). See the progress log. Left to the roles' iterations: a listener's
  certificate read again when its files change (done with I108, decision 44), and `self_signed`
  (the role makes it, I105–I107); `/mesh/*` methods for the pages (I109).

### I105 LLM II: the node

- **Do**: `models` with their state (`disabled`, `error`, `ready`), checks every 60 s (15 s in
  `error`), `/node/proxy` on akio's asynchronous HTTP client: each API's URL, key header, the
  headers and query that go upstream, `upstream` set in a JSON body or a form, bodies streamed
  both ways under the stream's credit, `connect_timeout`, `first_byte_timeout`, `idle_timeout`
  and `timeout`; the node's info pushed (200 ms apart, with its sequence).
- **Done when**: fit's `llm/node` proxy and model tests pass ported against a mock upstream of each
  API (streamed events, slow and cut upstreams, a large body, the model renamed).
- **Touches**: `akit-llm`.
- **fit**: `llm/node/{node,models,proxy,push}.go`, `llm/internal/model`.
- **Status**: done (2026-11-27). See the progress log. The node's management methods (models
  saved, deleted and checked by its pages or a hub, its profile, settings and upstream bounds) are
  I108's and I109's; its info's hardware is I108's.

### I106 LLM III: the hub

- **Do**: the node table (`max_nodes`, the offline seen longest ago forgotten), the models of its
  online nodes pushed to proxies, `/hub/proxy` picking the least loaded node and relaying the
  frames under each stream's credit (up to 3 nodes before the head), the node list with its
  bounds; `/hub/node/call` and `/hub/node/stream` for the pages.
- **Done when**: fit's `llm/hub` tests pass ported; an end-to-end call agent → proxy → hub → node
  → mock upstream streams both ways.
- **Touches**: `akit-llm`.
- **fit**: `llm/hub`.
- **Status**: done (2026-11-27), but for `/hub/node/call`, `/hub/node/stream` and the node list's
  4 MiB bound, split into I106b. See the progress log.

### I106b LLM III b: the hub's calls for the pages

- **Do**: `/hub/nodes`, `/hub/node/call` and `/hub/node/stream` (a node's management methods
  relayed, where the node allows a hub to manage it), the hub's settings methods; the node list
  bounded at 4 MiB, the offline nodes left out first; the routes' counts (`mesh.Routes`) and
  `/mesh/status`.
- **Done when**: fit's `llm/hub` tests of the node calls and the list's bounds pass ported.
- **Touches**: `akit-llm`.
- **fit**: `llm/hub/{manage,nodelist}.go`, `llm/internal/mesh/routes.go`.
- **Status**: done (2026-11-27). See the progress log. The roles' other `/mesh/*` methods (peers,
  dial, listen, limits) are I109's.

### I107 LLM IV: the proxy

- **Do**: the agents' API on `api.address` (a binding of its own, TLS off loopback): OpenAI's,
  Anthropic's, Gemini's, Ollama's and Cohere's paths, the model lists, API keys (`ah-`, SHA-256
  kept, compared in constant time), routes to direct nodes then hubs (4 at most before the head),
  `X-Akit-Node`, each API's error shape and status, `max_conns`, `max_inflight`,
  `max_body_bytes` and the timeouts.
- **Done when**: fit's `llm/proxy` and `llm/e2e` tests pass ported.
- **Touches**: `akit-llm`, `akit`.
- **fit**: `llm/proxy`, `llm/e2e`.
- **Status**: done (2026-11-27). See the progress log. The proxy's pages' methods (keys made and
  deleted, its API settings, its stats) are I109's.

### I108 LLM V: the node's management

- **Do**: the hardware read every `refresh_interval` and the GPUs' status on a small pool (2
  running, 16 waiting), the fixed actions and GPU settings as jobs (8 running, 200 kept, 1 MiB of
  output each, `job_timeout` killing the process group), never a command of the caller's, never
  through a shell; the methods the pages and, with `allow_hub_manage`, a hub call.
- **Done when**: fit's `llm/node` action, job and GPU tests pass ported on Linux and macOS.
- **Touches**: `akit-llm`.
- **fit**: `llm/node/{actions,jobs,exec,gpu,hwinfo_*}.go`, `llm/internal/gpu`.
- **Status**: done (2026-11-27). See the progress log. akio's A247 (the effective user), A248 (a
  process group's signal) and A249 (a file system's space) replaced its stopgaps (akio
  `a8171fda`).

### I109 The roles' pages

- **Do**: each role's `console` behind logins as `admin.console`'s, and the roles' modules on
  `admin.console`: fit's workbench pages renamed (decision 037), the tunnel's API and the LLM
  roles' `/mesh/*`, `/node/*`, `/hub/*` and `/proxy/*` methods for the pages, every change written
  back into the role's member as a config edit.
- **Done when**: fit's role page tests pass ported; a page's change is applied, in the history, and
  refused when it does not load.
- **Touches**: `akit-admin`, `akit-tunnel`, `akit-llm`, `tools/console-pages.py`.
- **fit**: `app/roleconsole`, `app/workbench`, `tunnel/*/api.go`, `llm/internal/webui`.
- **Status**: done (2026-11-27) for the roles' consoles and the hub's pages; the tunnel's node's
  and proxy's pages split into I109b, the LLM roles' into I109c (decision row 46). See the
  progress log.

### I109b The tunnel's node's and proxy's pages

- **Do**: the node's module (fit's `tunnel/node/api.go`: its status, with its hubs' links, its
  services' round trips and its tunnels; its hubs added, changed and removed; its services set;
  a tunnel closed) and the proxy's (fit's `tunnel/proxy/api.go`: its status, with each hub's nodes
  and their shares by round trip (fit's `Weights`), its forwards and web proxies; its hubs; a
  hub's node asked for its info or given services; its meta; its forwards added and removed; a
  tunnel closed), on I109's consoles; `akit run` stops refusing their `console`.
- **Done when**: fit's node and proxy page tests pass ported; a change on their pages is applied,
  in the history, and refused when it does not load.
- **Touches**: `akit-tunnel`.
- **fit**: `tunnel/node/api.go`, `tunnel/proxy/api.go`, `tunnel/internal/common/hubs.go`.
- **Status**: done (2026-11-27). See the progress log. With it, the roles' consoles' certificates
  read again when their files change (decision rows 45 and 61).

### I109c The LLM roles' pages

- **Do**: fit's `llm/internal/webui` on I109's consoles, for the LLM hub, node and proxy:
  `GET /api/me` (the user, the role's identity, a proxy's API URL), `POST /api/rpc<method>` for
  every method of the role's router, called as its own pages through `akit_llm::local::Local`
  (I106b) on the role's pool, and `POST /api/stream<method>` for its stream methods as
  Server-Sent Events, at most 16 at once, each frame released to the stream only as the browser
  takes it, 30 s at most per wait; edits written back by the methods' own `role::Base::edit`;
  `akit run` serves their `console`.
- **Done when**: fit's `webui` tests (`api_test.go`) pass ported, against akit's hub, node and
  proxy.
- **Touches**: `akit-llm`.
- **fit**: `llm/internal/webui`, `llm/internal/role` (`applyConsole`).
- **Status**: done (2026-11-27). See the progress log. The methods the pages call that the roles
  lack are I109d's (decision row 47).

### I109d The LLM roles' methods for their pages

- **Do**: the methods fit's LLM pages call that akit's roles lack: `/mesh/dial`, `/mesh/undial`,
  `/mesh/kick`, `/mesh/listen`, `/mesh/limits/get` and `/set`, `/mesh/tokens/list`, `/create`,
  `/expiry` and `/revoke` (fit's `llm/internal/role`), and the proxy's `/proxy/api/get` and `/set`,
  `/proxy/keys/list`, `/create` and `/delete`, `/proxy/models`, `/proxy/node/list`,
  `/proxy/profile/set` and `/proxy/stats` (fit's `llm/proxy`), each change written back with
  `role::Base::edit`; the identity's `http_url`, the console's URL.
- **Done when**: fit's role and proxy method tests pass ported; the pages' calls answer as fit's.
- **Touches**: `akit-llm`.
- **fit**: `llm/internal/role/{role,settings,tokens}.go`, `llm/proxy/{keys,nodes,stats,role}.go`.
- **Status**: done (2026-11-27). See the progress log. The console's URL is the one its console
  server tells the role (`akit_roles::pages::Module::console_url`, decision row 64), a port chosen
  when the console starts too.

### WebRTC

fit's I87 and I108–I111 (its [WebRTC guide](https://github.com/lesismal/fit/blob/main/docs/webrtc.md),
its decision 029, and its packages `webrtc/turn`, `webrtc/media` and `config/webrtc.go`), in five
iterations ([decision 039](decisions/039-webrtc.md)). Three roles of the config, run by I100's host
on the listeners' akio engine: `webrtc.turn`, a TURN server (RFC 8656) on `akio-turn`;
`webrtc.media`, the UDP port the `whip` and `whep` handlers' PeerConnections share, an SFU on
`akio-webrtc`'s ICE lite `RtcServer`; `webrtc.proxy`, the UDP port through which the peers of the
media servers behind the `webrtc_proxy` handler are relayed, each new peer routed by the ICE ufrag
of its first STUN request. What they show outside is akit's (decision 037: `SOFTWARE` `akit`, the
metrics `akit_turn_*` and `akit_webrtc_*`); the wire is the RFCs', so that fit's and akio's
clients, browsers and pion reach them alike. The handlers' `auth` names a `media_auth` policy, the
Streaming and media auth track's: it is refused as not supported yet until that track reads
`media_auth`.

### I110 WebRTC I: `webrtc` in the config

- **Do**: `webrtc.turn`, `webrtc.media` and `webrtc.proxy` read as strictly as the rest, with
  fit's fields, defaults, bounds and checks (`config/webrtc.go`): the TURN server's `listen`,
  `listen_tcp`, `listen_tls` with `tls.certificates`, `realm`, `users` (a password or the key it
  derives), `secret`, `relay_ip` and `public_ip` of one family, the port range, quotas, caps,
  lifetimes, `allowed_peers` and `denied_peers` (a prefix, an address, or an address and a port);
  the media server's `listen`, `public_ips`, `ice_servers` (`stun:`, `stuns:`, `turn:`, `turns:`,
  safe in a `Link` header), `turn_urls` (needing `webrtc.turn`'s `secret`), `codecs` and limits;
  the proxy's `listen`, `public_ips`, limits, `relay_ip` and port range; each one's `access`. Their
  addresses join the one-address-one-server check (fit's `config/bindings.go`). The handlers
  `whip`, `whep` (`stream`, a name of 1 to 128 of `[A-Za-z0-9._~-]`) and `webrtc_proxy`
  (`upstream`, `media_addrs`, `timeout`, `max_sdp_bytes`, `action`), their `auth` refused as not
  supported yet. `akit run` refuses the roles and handlers until their iterations run them.
- **Done when**: fit's `config/webrtc_test.go` and the WebRTC cases of `bindings_test.go` and
  `more_test.go` pass ported; fit-examples' `webrtc-turn`, `whip-whep` and `webrtc-proxy` pass the
  gate; the reference lists every field; the v1 freeze marks them as additions.
- **Touches**: `akit-config` (`webrtc`), `akit`, `tests/compat`, `docs/reference`.
- **fit**: `config/webrtc.go`, `config/bindings.go`, `webrtc/media/handler.go`,
  `webrtc/media/proxyhttp.go`; I87, I109, I110.
- **Status**: done (2026-11-27). See the progress log. The handlers answer 503 until their roles run,
  as fit's do, and `akit run` refuses them.

### I111 WebRTC II: the TURN server

- **Do**: `webrtc.turn` on `akio-turn`'s `TurnServer`, run by `akit run`: UDP on `listen` (one
  binding per address, `access` filtering a new client's datagrams), TCP on `listen_tcp` and TLS on
  `listen_tls` (`TurnServer::stream`, akio-tls with the certificates from files); the users' keys
  and the coturn-style `secret` (time-limited credentials), the realm, `relay_ip` and `public_ip`;
  `max_allocations` (508), `max_allocations_per_user` (486), `max_permissions`, `max_channels`
  and the lifetimes; the peer rules over akio-turn's denial of internal addresses, port-aware,
  with akit's own addresses reached on no port that `allowed_peers` does not name; a reload that
  changes the users, secret, peer rules and access in place and starts a new server for the rest,
  draining the old one for `-shutdown-timeout`; the `webrtc` logger; the server's counters in
  `/metrics`. Where akio-turn lacks fit's hooks (a relay port range, a username's bandwidth, the
  events, limits changed in place, a drain, the nonce secret, the stream bounds), an akio request
  and a recorded stopgap.
- **Done when**: fit's `webrtc/turn` tests pass ported where akio-turn serves them, with
  `akio-turn`'s client and fib's (a Go program built from fit's module tree): an allocation relays
  both ways to a peer by indication and channel, over UDP, TCP and TLS; a wrong password and an
  expired time-limited credential are refused; the quotas refuse with 486 and 508; a private peer
  is refused unless allowed; a reload of the users keeps the allocation, one of the address moves
  the server.
- **Touches**: `akit-webrtc` (new, `turn`), `akit`, `akit-roles`.
- **fit**: `webrtc/turn`; I87, I111.
- **Status**: done (2026-11-27). See the progress log. Stopgaps until akio's A256-A258 (decision 039):
  a port range refused at run time; bandwidth, nonce secret and stream bound not applied.

### I112 WebRTC III: the TURN server on akio's hooks

- **Do**: the stopgaps of I111 replaced once akio serves its requests: relays from `port_min` to
  `port_max`, `user_bandwidth` (a token bucket a username and direction, the datagrams past it
  dropped and counted), the events counted and logged (allocated, refreshed, freed by reason,
  refused by code, credentials failed), the quotas, caps and lifetimes changed in place, a drain
  that refuses new allocations while the held ones run out, `nonce_secret`, `max_stream_message`
  and `stream_idle_timeout`, the server's own relayed addresses reached by its clients.
- **Waits on**: akio API requests A256, A257 and A258.
- **Done when**: fit's `webrtc/turn` tests of I111 pass ported (`turn_test.go`'s bandwidth,
  events, caps and drain cases, `apply_test.go`).
- **Touches**: `akit-webrtc`.
- **fit**: `webrtc/turn`, `webrtc/turn/limiter.go`; I111.
- **Status**: done (2026-11-27). See the progress log.

### I113 WebRTC IV: WHIP and WHEP

- **Do**: `webrtc.media` on `akio-webrtc`'s `RtcServer` (ICE lite, every PeerConnection on one UDP
  port, `access` filtering a new address's datagrams), and the handlers `whip` and `whep`: a
  publisher's offer answered with the first of its codecs of each kind that `codecs` lists, its
  media forwarded to each viewer of its stream, the viewers' key frame requests passed to it at
  most once a `key_frame_interval`; `max_bitrate` told as REMB and enforced with two seconds of
  burst; DELETE and OPTIONS per RFC 9725 and the WHEP draft (PATCH answered 405, as fit); ICE
  servers and `turn_urls` with credentials made from `webrtc.turn`'s secret in `Link` headers;
  the limits (PeerConnections, streams, viewers a stream, the offer's size), `connect_timeout`
  and `ice_timeout`; sessions kept by a reload that keeps `listen` and `public_ips`, ended by one
  that does not; `/metrics`.
- **Waits on**: nothing that stops it: akio requests A259 (a peer's own configuration), A260 (RTP
  forwarding) and A261 (REMB sent, ICE timeouts) have planned stopgaps, frames forwarded in place of
  packets among them.
- **Done when**: fit's `webrtc/media` tests of the media server pass ported with akio-webrtc's
  `Endpoint` as publisher and viewers, and fib's PeerConnection (a Go program) publishes and plays
  through akit: a publisher gone ends its viewers; slow and cut viewers do not hold the publisher;
  the limits refuse.
- **Touches**: `akit-webrtc` (`media`), `akit-handler` or `akit`, `akit-roles`.
- **fit**: `webrtc/media/{media,session,handler}.go`; I109.
- **Status**: done (2026-11-27). See the progress log.

### I114 WebRTC V: WHIP and WHEP proxied

- **Do**: the handler `webrtc_proxy` and the role `webrtc.proxy`: an offer sent to a media server
  of the route's upstream (its pick, health and timeouts), the answer's candidates replaced by the
  proxy's port and its ufrag remembered against the media server's address (`media_addrs`, or the
  answer's first host or server-reflexive candidate), the session's URL rewritten to akit's; the
  UDP port routing a new peer address by the USERNAME of its first STUN Binding request, then
  relaying its 5-tuple through a socket of its own toward the media server (`relay_ip`, the port
  range), with `max_sessions`, `max_relays` (8 a session), `session_timeout` and `idle_timeout`.
- **Done when**: fit's `proxy_test.go`, `proxy_edges_test.go` and `proxy_ports_test.go` pass
  ported: two media servers behind one akit port each get their own peers; a peer's datagrams
  before its Binding request are dropped; a media server gone frees its routes.
- **Touches**: `akit-webrtc` (`proxy`), `akit-upstream`, `akit`.
- **fit**: `webrtc/media/{proxy,proxyhttp,relay}.go`; I110, I111.
- **Status**: done (2026-11-27). See the progress log.

### Streaming and media auth

fit's I115–I117 (its [streaming guide](https://github.com/lesismal/fit/blob/main/docs/streaming.md),
its decision 030, and its packages `mediaauth`, `streaming` and `handler/mediapages`,
`config/mediaauth.go` and `config/streaming.go`), in seven iterations
([decision 040](decisions/040-streaming-and-media-auth.md)). `media_auth` names the policies of who
may publish and play which streams; `streaming` runs one media hub on akio-media beside the gateway,
on the listeners' engine, with RTMP, RTSP and SRT listeners of its own and handlers that play its
streams over HTTP-FLV, HLS and WHEP; fit's media pages are a room call and publish and play pages
over WHIP and WHEP. Every name akit shows is akit's (decision 037: the cookie `akit_media_token`,
`akit media-token`, the metrics `akit_streaming_*`); the tokens akit signs are fit's format, so that
each takes the other's (decision 040). The media protocols are the standard ones, so akit's role
and fit's interoperate through ffmpeg and standard clients. What fit added to these members later
(I119's keyring and `media_tokens`, the media library's channels, push targets and signed URLs) is
the Media library and channels track's, refused as not supported yet until then.

### I120 Streaming and media auth I: `media_auth` and `streaming` in the config

- **Do**: the two members read as strictly as the rest, with fit's fields, defaults, bounds and
  checks (`config/mediaauth.go`, `config/streaming.go`): the policies' names, tokens (or their
  SHA-256), users (a password or a bcrypt hash), `secret` or `secret_file`, `public`, `token_ttl`
  and stream patterns; the role's limits, its `rtmp`, `rtsp`, `srt` and `webrtc` listeners with
  their timeouts and bounds, and its `access`; the policies the listeners name, across files; their
  addresses in the one address, one server check. Refused as not supported yet: a policy's `keys`
  and `url_signing` (fit's I119, the media library), the role's `channels` and `push` (the media
  library), `mptcp`, RTMP's `max_message_bytes` (akio A263), RTSP's `auth_methods`, `realm` and
  `idle_timeout` (akio A264). `akit run` refuses a config with either member until I121 and I122 run them.
- **Done when**: fit's `config/mediaauth_test.go` and `streaming_test.go` cases pass ported (those
  akit refuses as not supported yet, so refused); fit-examples' `streaming` passes the gate but for
  its handlers; the reference lists every field; the v1 freeze marks them as additions.
- **Touches**: `akit-config` (`media`, `binds`), `akit-roles` (`members`), `akit`, `tests/compat`,
  `docs/reference`.
- **fit**: `config/mediaauth.go`, `config/streaming.go`, `config/bindings.go`; I115, I116.
- **Status**: done (2026-11-27). See the progress log.

### I121 Media auth II: the policies, the checks, `akit media-token`

- **Do**: fit's package `mediaauth` in a new crate, `akit-media`: static and signed tokens (fit's
  format), users with a plaintext password (compared in constant time) or a bcrypt hash (checked on
  a bounded pool of the crate's own, as fit's: a quarter of the CPUs, 256 waiting, 5 s; a password
  found right remembered as an HMAC under the policy's random key), public actions, stream
  patterns; the credentials of an HTTP request (`Bearer`, `Basic`, `?token=`, the cookie
  `akit_media_token`) and of a URL's query; the guard of an HTTP request (401 with a Bearer
  challenge, 403, 503 with `Retry-After`; a bcrypt check with the request suspended); a token in
  the query written `REDACTED` for the access log; the policies by engine and name, changed in place
  on every config applied by the role `media_auth`; `secret_file` read at each apply and watched by
  `-watch-certs`; `akit media-token`.
- **Done when**: fit's `mediaauth_test.go` cases (match, allow, public, bcrypt, issue, registry,
  the secret file) and `TestGuard` pass ported; a token fit's `media-token` signed is taken, and
  akit's is fit's byte for byte for the same claims; `akit media-token` signs a token the policy
  takes and refuses what fit's refuses.
- **Touches**: `akit-media` (new: `auth`, `http`, `role`), `akit` (`media-token`, `ROLES`).
- **fit**: `mediaauth/mediaauth.go`, `http.go`, `registry.go`, `pool.go`, `cli/mediatoken.go`;
  I115.
- **Status**: done (2026-11-27). See the progress log.

### I122 Streaming I: the role's hub and its RTMP, RTSP and SRT listeners

- **Do**: `streaming` run by `akit run` on akio-media's hub, its listeners added to the listeners'
  engine: RTMP, RTSP (interleaved RTP; a SETUP asking for UDP answered 461) and SRT, each with its
  `auth` (RTMP's query, SRT's stream ID, RTSP's URL query until akio A264), `max_conns`, timeouts
  and `play_wait`, and the role's `access` then the global one on akio's accept filter; a reload
  changes `auth` and `access` in place, starts a listener whose other fields changed again, and the
  hub when its limits changed; a bcrypt user refused once with each protocol's retry while the pool
  checks the password; the metrics `akit_streaming_*`.
- **Done when**: fit's `streaming_test.go`, `listeners_test.go`, `limits_test.go` and
  `access_test.go` cases pass ported, synchronizing on the hub's state rather than on time; ffmpeg
  publishes over RTMP, RTSP and SRT (where its build has libsrt) with and without valid credentials
  and plays back over each, the same commands passing against fit's binary; limits and reloads
  hold.
- **Touches**: `akit-media` (`streaming`), `akit` (`ROLES`), `docs/reference`.
- **fit**: `streaming/streaming.go`, `listeners.go`, `rtspauth.go`; I116.
- **Status**: done (2026-11-27), RTSP's credentials and SRT's resource query on stopgaps
  (akio A264, A265). See the progress log.

### I123 Streaming II: `httpflv` and `hls`

- **Do**: the handlers on akio-media's `HttpFlv` and `Hls`, with `prefix`, `auth` (I121's guard),
  `wait` and `play_wait`, `cors`; HLS's `format` (the other with `?format=`), `target_duration`,
  `part_duration` (LL-HLS), `playlist_size`, `max_bytes` and `idle_timeout`, its segments kept
  across a reload that keeps its params, and a playlist fetched with `?token=` handing the token to
  every URI it names; 503 while the role does not run.
- **Done when**: fit's handler tests pass ported; HTTP-FLV, WebSocket-FLV and HLS (fMP4 and
  MPEG-TS) play with credentials and are refused without; the gate takes fit-examples' `streaming`
  but for `stream_whip` and `stream_whep`.
- **Touches**: `akit-media` (`handlers`), `akit-config`, `akit`, `tests/compat`, `docs/reference`.
- **fit**: `streaming/handlers.go`; I116.
- **Status**: done (2026-11-27), the prefix and the second format on stopgaps (akio A266). See
  the progress log.

### I124 Streaming III: `streaming.webrtc`, `stream_whip` and `stream_whep`

- **Do**: the role's WebRTC port on akio-media's `webrtc` feature (akio-webrtc, an ICE lite agent on
  one UDP port), and `stream_whip` and `stream_whep` serving WHIP and WHEP into and out of the hub:
  `auth` on the POST, a session's PATCH and DELETE without credentials, `max_sessions`,
  `connect_timeout`, `play_wait`, `max_offer_bytes`, `public_ips`, and `ice_servers` in `Link`
  header fields.
- **Done when**: fit's WHIP and WHEP tests pass ported; a stream published over WHIP plays over RTMP
  and HLS, and one published over RTMP over WHEP; fit-examples' `streaming` valid.
- **Touches**: `akit-media`, `akit-config`, `tests/compat`, `docs/reference`.
- **fit**: `streaming/handlers.go`, `listeners.go` (`applyWebRTC`); I116.
- **Status**: done (2026-11-27), `play_wait` and a port of 0 on stopgaps (akio A267, A268). See
  the progress log.

### I125 The media pages

- **Do**: fit's I117: the handler `media_pages`, its assets fit's renamed (decision 037), the login
  against the policy's users that issues a signed token as the HttpOnly cookie
  `akit_media_token`, and the bounded room API; I118's chat with it when that is ported.
- **Done when**: fit's `handler/mediapages` tests pass ported; fit-examples' `media-pages` valid.
- **Touches**: `akit-media` (`pages`), `akit-config`, `tests/compat`, `docs/reference`.
- **fit**: `handler/mediapages`; I117, I118.
- **Status**: done (2026-11-27) with the chat (fit's I118); `libraries`, `vod` and `channels` wait
  for the media library's track. See the progress log.

### I126 Media auth on the WebRTC track's handlers

- **Do**: `auth` on `whip`, `whep` and `webrtc_proxy` (with `action`) with I121's guard, a session's
  DELETE without credentials, as fit's I115 has them.
- **Done when**: fit's tests of `auth` on those handlers pass ported.
- **Touches**: the WebRTC track's handlers, `akit-config`.
- **fit**: `webrtc/media`; I115.
- **Status**: done (2026-11-27 for `whip` and `whep`, 2026-11-28 for `webrtc_proxy` once I114
  landed). See the progress log.

### Media library and channels

fit's I131–I139 (its [media library guide](https://github.com/lesismal/fit/blob/main/docs/media-library.md),
its decision 032, and its packages `medialib`, `handler/vod`, `streaming/channels`, `mediaauth`'s
`urlsign.go` and `sessions.go`, `handler/mediatokens` and `handler/mediapages`' library and player
pages), with fit's I119 (`media_auth`'s `keys` and `media_tokens`), on which the signed URLs build, in
ten iterations ([decision 043](decisions/043-media-library.md)). A library is directories of MP4
files scanned into a catalog; `vod` serves an item as HLS, fMP4 or MPEG-TS segments cut at keyframes
from its sample tables without transcoding, and the file itself with ranges; channels play items into
the streaming role's hub as live streams, which push targets relay to outside servers; `url_signing`
makes playback URLs that expire, bound to one resource and, if asked, to the viewer's address and
session; `encrypt` serves AES-128 segments whose keys only a grant for the resource fetches.
akio-media has what fit asked of fib for this track: the reader of MP4 files that are not fragmented
and the planner that cuts them into segments (`akio_media::mp4`, akio ADR-097: fit's I131, fib's
A64), fMP4 and MPEG-TS muxers, and AES-128 and SAMPLE-AES in its live HLS (fib's A69); what it lacks
is asked as akio A295–A300. Names akit shows are akit's (decision 037), formats fit's (decision 043).

### I140 Media library I: decision 043, `media_library` in the config

- **Do**: decision 043; the top-level `media_library` read as fit's `config/medialibrary.go`: named
  libraries with `roots`, the `files` and `exclude` patterns, `follow_symlinks`, `scan_interval`, the
  catalog's and the file pool's bounds, `secret` or `secret_file`, and the uploads' `upload_dir`,
  `max_upload_bytes`, `max_uploads`, `min_free_bytes` and `upload_expiry`, with fit's defaults and
  checks (names unique, roots not inside one another, the patterns, `upload_dir` inside a root);
  `akit run` refuses the member until I141 runs it. fit's I131 (the MP4 reader) asks nothing of akit:
  akio-media's `mp4` is it.
- **Done when**: fit's `config/medialibrary_test.go` cases pass ported; the reference lists every
  field; the v1 freeze marks them as additions.
- **Touches**: `akit-config` (`medialib`), `akit-roles` (`members`), `tests/compat`, `docs/reference`.
- **fit**: `config/medialibrary.go`; I131, I132.
- **Status**: done (2026-11-27); the uploads' fields refused as not supported yet until I149. See the
  progress log.

### I141 Media library II: the catalog

- **Do**: fit's `medialib` in `akit-media`: the role `media_library` keeping each engine's libraries
  by name, changed in place on reload; a library scanning on a thread of its own when made, every
  `scan_interval`, when a reload changes what it scans, and when asked: roots walked against
  `max_files` and fit's depth, symbolic links out of a root refused unless `follow_symlinks`, files
  grouped into items by sidecar (`<name>.json`) or by name (rendition labels, subtitles, posters),
  IDs from the path or the sidecar, media files probed with akio-media's `mp4` (at most `max_probes`
  at once), unchanged files not probed again, problems listed, the catalog bounded by `max_items`
  and `max_catalog_bytes`; the file pool on which serving reads files; the parsed movies (their
  sample tables) kept under `max_table_bytes`, read once for every request that waits; subtitles as
  WebVTT; the Admin API's `GET /media/library`, `GET /media/library/<name>`,
  `GET /media/library/<name>/items/<id>` and `POST /media/library/<name>/rescan`; the metrics
  `akit_media_library_*`.
- **Done when**: fit's `medialib` tests of the catalog, the scan, the tables and the pool pass ported
  on fit's fixtures (the same items, IDs, renditions and problems fit lists), synchronized on the
  library's status rather than on time; fit's binary and akit list the same library alike.
- **Touches**: `akit-media` (`library`), `akit` (`ROLES`), `akit-admin`.
- **fit**: `medialib`, `admin/medialib.go`; I132.
- **Status**: done (2026-11-27), a probe reading the `moov` whole until akio's A295. See the
  progress log.

### I142 Video on demand: `vod`

- **Do**: fit's `handler/vod` on a library: per item a multivariant playlist (renditions as variants
  with `BANDWIDTH`, `RESOLUTION` and `CODECS`; audio and subtitle groups), media playlists of fMP4
  or MPEG-TS segments cut by akio-media's `mp4::Plan` near `segment_duration`, init sections, WebVTT,
  the poster, and the file itself with `Range`; fit's URL names; built on the library's file pool
  from its parsed movies, kept in a cache bounded by `max_bytes` and `max_segment_bytes` and shared
  by handlers of the same params; `ETag`, `Last-Modified` and `cache_control`; `auth` with the action
  `play` on `vod/<library>/<id>`; 503 before the library's first scan.
- **Done when**: fit's `handler/vod` tests pass ported; ffprobe reads every playlist and segment of
  fit's fixtures; ffmpeg plays an item through akit's playlist; a file changed while it plays is
  answered 404 and its cache entries dropped; fit's binary and akit serve the same library with the
  same variants.
- **Touches**: `akit-media` (`vod`), `akit-config`, `tests/compat`, `docs/reference`.
- **fit**: `handler/vod`; I133.
- **Status**: done (2026-11-28), `encrypt` refused as not supported yet until I147, `timeout` on a
  stopgap (akio A296). See the progress log.

### I143 Media tokens: `media_auth`'s `keys` and `media_tokens`

- **Do**: fit's I119: a policy's `keys` ring in place of `secret` or `secret_file` (a token signed
  with one key and checked against all), and the handler `media_tokens`, which a site's backend calls
  to sign tokens in batches and to revoke a key (32 random bytes written to its file, atomically, on
  a bounded pool).
- **Done when**: fit's `handler/mediatokens` tests and `mediaauth`'s keyring tests pass ported; a
  token fit signs with a named key is taken by akit, and the other way.
- **Touches**: `akit-config` (`media`), `akit-media` (`auth`, `tokens`).
- **fit**: `handler/mediatokens`, `mediaauth/manage.go`; I119.
- **Status**: done (2026-11-28); `url_base` and `url_prefixes` came with I144. See the progress log.

### I144 Playback URLs that expire: `url_signing`

- **Do**: fit's I135: `media_auth`'s `url_signing` (`ttl`, `play_grace`, the viewer's address or its
  /24 or /64, a session, `cookie`, `max_sessions` with `on_limit`, `referers`, `origins`); URLs signed
  for a resource's path prefix, checked by `vod`, `hls` and `httpflv` on the I/O thread without a
  callback; playlists handing their segments, keys and subtitles a child grant; sessions per subject
  tracked and bounded; `media_tokens`' `POST <prefix>/urls`; tokens and signatures written
  `REDACTED`.
- **Done when**: fit's `mediaauth/urlsign_test.go` and `handler/mediatokens/urls_test.go` cases pass
  ported; a URL fit signs plays on akit and one akit signs on fit, for the same key and resource.
- **Touches**: `akit-config`, `akit-media`.
- **fit**: `mediaauth/urlsign.go`, `sessions.go`, `viewer.go`, `handler/mediatokens/urls.go`; I135.
- **Status**: done (2026-11-28); the Admin API's sessions and refusals come with the console's
  pages (I149). See the progress log.

### I145 Channels: files played as live streams

- **Do**: fit's I134's channels: `streaming.channels`, library items played in order, shuffled,
  looped or on a schedule in a time zone, published into the hub under the channel's stream, paced by
  the samples' times on akio's timers, timestamps continuous from item to item, served by every
  egress; a reload taking effect at the next item; the Admin API listing channels and starting,
  stopping and skipping.
- **Done when**: fit's `streaming/channels` tests pass ported, on the hub's state rather than on
  time; ffmpeg plays two items back to back over HLS and RTMP without a gap or a jump.
- **Touches**: `akit-config` (`media`), `akit-media` (`channels`), `akit-admin`.
- **fit**: `streaming/channels`; I134.
- **Status**: done (2026-11-28); the timers on akit-media's deadline thread until akio's A296. See
  the progress log.

### I146 Push targets

- **Do**: fit's I134's `push`: `streaming.push` and a channel's `push`, relaying a stream of the hub
  to an outside RTMP or SRT server, reconnecting with backoff, kept across a reload that keeps its
  stream, URL and `connect_timeout`; their state in the Admin API.
- **Done when**: fit's push tests pass ported; a target (akit itself and fit's role) receives the
  stream and gets it back after it restarts.
- **Touches**: `akit-config`, `akit-media` (`channels`).
- **fit**: `streaming/channels/push.go`; I134.
- **Status**: done (2026-11-28); `rtmps://` waits for akio's A297, an RTMP push's callbacks for
  A298. See the progress log.

### I147 Encrypted segments

- **Do**: fit's I136: `encrypt` on `vod` (AES-128 a segment, a key an item derived from the library's
  secret, the IV the segment's number) and on a channel's HLS (akio-media's `HlsEncryption`, a key a
  channel rotated every `key_rotation` segments); keys served only to a grant for their resource.
- **Done when**: fit's encryption tests pass ported; ffmpeg plays encrypted items and channels; a key
  asked without a grant, or with one for another resource, is refused; the key fit derives for an
  item is akit's for the same secret, library and item.
- **Touches**: `akit-media` (`library`, `vod`, `channels`), `akit-config`.
- **fit**: `medialib/keys.go`, `handler/vod`, `streaming`; I136.
- **Status**: done (2026-11-28). See the progress log.

### I148 A video site: the media pages' library and player pages

- **Do**: fit's I137: `media_pages`' `libraries`, `vod` and `channels`, its library and player pages
  behind the policy's login, signing through `url_signing`, hls.js vendored as fit vendors it;
  fit-examples' `video-site` in the gate; `docs/media-library.md` and its Chinese twin.
- **Done when**: fit's `handler/mediapages` library and player tests pass ported; fit-examples'
  `video-site` passes the gate.
- **Touches**: `akit-media` (`pages`), `akit-config`, `tests/compat`, `docs`.
- **fit**: `handler/mediapages`; I137.
- **Status**: done (2026-11-28); the guide is `docs/guides/media-library.md`, beside akit's other
  guides. See the progress log.

### I149 The console's media library pages, and its files managed

- **Do**: fit's I138 and I139: the console's pages for libraries, items with a preview, channels,
  URL signing and sessions; a library's files managed from them: resumable uploads into
  `upload_dir` (`POST`, `PATCH`, `HEAD`), rename, move and delete, sidecar edits, each refused while
  in use unless forced; the Admin API's endpoints behind them.
- **Done when**: fit's `medialib` upload and manage tests pass ported; the pages work in a browser
  against a running akit.
- **Touches**: `akit-media` (`library`), `akit-admin`.
- **fit**: `medialib/upload.go`, `medialib/manage.go`, the workbench's `gw.medialib`; I138, I139.
- **Status**: done (2026-11-28): the pages' read side and its endpoints, the uploads, and the
  files renamed, moved and deleted and their sidecars edited. See the progress log.

### BitTorrent

fit's I196–I210 (its [BitTorrent guide](https://github.com/lesismal/fit/blob/main/docs/bittorrent.md),
its decision 037, its packages `bittorrent`, `bittorrent/tracker`, `handler/btstream`,
`handler/btpublish`, `config/bittorrent*.go`), in ten iterations. Two roles of the config:
`bittorrent.client` downloads and seeds torrents kept in its `data_dir` across restarts, and
`bittorrent.tracker` answers announces and scrapes, over HTTP through the routes' `bt_tracker`
handler and over UDP on its own `listen`. They run on akio-bittorrent's `Client` and
`TrackerServer`, beside the gateway, by `akit run` (I100's host). What fit asked of fib for them
(fib's A75–A79, A85–A88) akit asks of akio where akio-bittorrent lacks it (A283–A288): the client
on the listeners' engine, peers refused by address and limits changed at run time, the tracker
store's bounds in place. The roles' files are fit's (`torrents.json`, `torrents/<id>.torrent`) so
that a data directory moves between fit and akit; resume data is akio's own format, and fit's is
refused and the data checked again (decision row 75). Nothing blocks an I/O thread: storage and
hashing run on akio-bittorrent's disk pool, the state files on the role's own thread, and the
tracker's announces are a lookup and a shard lock. fit's I205 (interop, failure tests) is in
each role's iteration: akit's tracker with fit's client and aria2c, akit's client with fit's
tracker and seeder, on loopback only. fit's I206 (the cluster's view of its members' torrents)
waits for the Cluster management track.

### I150 BitTorrent I: `bittorrent` in the config

- **Do**: `bittorrent.client` and `bittorrent.tracker` read as strictly as the rest, with fit's
  fields, defaults, bounds and checks (`config/bittorrent.go`, `config/bittorrent_tracker.go`):
  the client's `listen` and `data_dir` (required), `download_dir`, `encryption`, `dht`, `pex`,
  `utp`, `lsd`, `disk_workers`, `disk_queue_bytes`, `save_interval`, `limits` and `console`; the
  tracker's `listen`, `interval`, `min_interval`, `peer_ttl`, its store's bounds, `max_numwant`,
  `max_scrape`, `allow`, `allow_files`, `access` and `console`. The client's port in the one
  address check for TCP and UDP, the tracker's for UDP (fit's `bindings.go`); the `bittorrent`
  logger. What a later iteration runs is refused as not supported yet, naming its field:
  `categories`, `watch_dir` and its bounds, `url_timeout`, `alt_speed`, the client's `access`, the
  limits akio cannot set yet (`max_conns`, `max_half_open`, `max_active_*`, `min_free_bytes`),
  `publish`, `rss`, the tracker's `auth` (media_auth) and `store`. `akit run` refuses a config
  with a role until the role's iteration runs it.
- **Done when**: fit's `config/bittorrent_test.go` and `bittorrent_tracker_test.go` cases pass
  ported; fit-examples' `bittorrent-*` pass the gate or fail only as not supported yet; the
  reference lists every field; the v1 freeze marks them as additions.
- **Touches**: `akit-config` (`bittorrent`), `akit`, `tests/compat`, `docs/reference`.
- **fit**: `config/bittorrent.go`, `config/bittorrent_tracker.go`, `config/bindings.go`; I197,
  I201.
- **Status**: done (2026-11-27). See the progress log.

### I151 BitTorrent II: the tracker role

- **Do**: `bittorrent.tracker` on akio-bittorrent's `TrackerServer`, in a new crate
  `akit-bittorrent`: HTTP announces and scrapes through the `bt_tracker` handler (fit's
  `bittorrent/tracker/handler.go`: the path's last segment, refusals as failure reasons, 503
  while the role does not run), UDP on `listen` added to the listeners' engine with the role's
  access at akio's filter, BEP 15 connection IDs keyed by a secret kept across reloads; fit's
  answers (`unregistered torrent`, `min interval`, 50 peers by default and `max_numwant` at most,
  a UDP answer within 1,400 bytes, `max_scrape`); the allow-list inline and in files, read again
  when one changes; access for HTTP in the handler; statistics (announces, scrapes, refusals by
  reason); the console's read-only routes (`/api/stats`, `/api/torrents`, `/api/torrents/<hash>`).
  A reload keeps the swarms when only the allow-list, access or answers change; a change of the
  store's bounds makes a new store until akio's A285.
- **Done when**: fit's tracker tests pass ported (announces and scrapes over HTTP and UDP, the
  allow-list and its files, access, bounds, reloads, a byte-at-a-time client, garbage datagrams);
  fit's client and aria2c (where installed) announce to akit's tracker and two fit clients find
  each other through it.
- **Touches**: `akit-bittorrent` (new), `akit-config`, `akit`.
- **fit**: `bittorrent/tracker`; I201, I209.
- **Status**: done (2026-11-27). See the progress log. The stopgaps of decision rows 77 and 79 went
  on akio's A285 (2026-11-29); its own HTTP and UDP sides stay (rows 78 and 110).

### I152 BitTorrent III: the client role

- **Do**: `bittorrent.client` on akio-bittorrent's `Client` (on the listeners' engine since akio's A283):
  the state in `data_dir` as fit's (`torrents.json`, `torrents/<id>.torrent`, resume data in
  `resume/`), written to a temporary file, synced and renamed, by the role's own thread at most
  every `save_interval`, at once for a change of the list, and at stop; restored at start without
  a check; a reload changes the rates and seed limits in place and makes a new client (the
  torrents carried over, resuming without a check) when `listen`, `encryption`, `dht`, `pex`,
  `utp`, `lsd`, `disk_workers` or `disk_queue_bytes` change, a new `data_dir` starting from that
  directory's state; a port taken brings the old client back. The role's API (add by magnet link
  or .torrent file, remove with or without the data, pause, resume, list, status) and the
  console's read-only routes (`/api/torrents`, `/api/torrents/<id>`).
- **Done when**: fit's role tests pass ported (a download between two roles on loopback, a restart
  resuming without reading the data, a magnet link's .torrent saved and restored from, a reload of
  limits keeping the peer, a `listen` change keeping the torrents, bad and oversized state files,
  broken torrents kept listed, the API's refusals); akit's client downloads from fit's seeding
  client found through fit's tracker, and fit's client from akit's.
- **Touches**: `akit-bittorrent`, `akit`.
- **fit**: `bittorrent/{role,state,api}.go`; I197.
- **Status**: done (2026-11-27). See the progress log. The stopgaps for akio's A283, A284 and
  A286 (decision row 75) are gone since akio `575ab8fe` (2026-11-29).

### I153 BitTorrent IV: adding torrents, categories, the queue

- **Do**: as fit's I198: .torrent URLs on akio's HTTP client (32 MiB, 5 redirects,
  `url_timeout`, 4 at once), `watch_dir` (.torrent and .magnet files, `.done` and `.failed`),
  categories (directories, limits, a `media_library` rescan once that track lands), the queue
  (`max_active_downloads`, `max_active_seeds`), the disk checked (`min_free_bytes`, akio's A249).
  A torrent's own download directory needs akio-bittorrent's storage for a magnet link (A286).
- **Touches**: `akit-bittorrent`, `akit-config`.
- **fit**: `bittorrent/{manage,fetch,watch}.go`; I198.
- **Status**: done (2026-11-27). See the progress log. A category's `limits` are I154's, its
  `media_library` the media library track's; a magnet link downloads into its directory on
  akio's A286 since 2026-11-29.

### I154 BitTorrent V: schedules, per-torrent limits, the client's access

- **Do**: as fit's I199: `alt_speed` with weekly schedules and a time zone, per-category and
  per-torrent limits, the client's `access` (akio's A284: peers refused by address, closed when a
  reload refuses them), and the connection limits akio sets at run time (`max_conns`,
  `max_half_open`, `upload_slots`, A284).
- **Touches**: `akit-bittorrent`, `akit-config`.
- **fit**: `bittorrent/manage.go`; I199.
- **Status**: done (2026-11-27). See the progress log. The client's `access` and connection
  limits, and a category's `max_conns` and `upload_slots`, came on akio's A284 with I154b: done
  (2026-11-29).

### I155 BitTorrent VI: `bt_stream`

- **Do**: as fit's I200: a torrent's file served by ranges while it downloads, the ranges asked
  read first (a reader of akio-bittorrent's that waits for pieces, A287), `max_streams`, timeouts,
  temporary torrents added from a magnet link (after media_auth's track for `auth`).
- **Touches**: `akit-bittorrent`.
- **fit**: `handler/btstream`; I200.
- **Status**: done (2026-11-29). See the progress log. Streams run on across a reload until they
  end, where fit's drain ends them.

### I156 BitTorrent VII: publishing

- **Do**: as fit's I202 and I209: `bittorrent.client.publish` and the `bt_publish` handler, a
  directory built into hybrid torrents on a bounded pool, seeded in place, web seeds at akit's
  static files, following the disk.
- **Touches**: `akit-bittorrent`, `akit-config`.
- **fit**: `bittorrent/{publish,publish_walk}.go`, `handler/btpublish`; I202, I209.
- **Status**: done (2026-11-28). See the progress log. Since akio's A288 (2026-11-29)
  `whole_dir` builds the files the walk keeps, and a build stops with its entry.

### I157 BitTorrent VIII: the Admin API, events, `akit bt`, metrics

- **Do**: as fit's I203 and I210: `/bittorrent/...` on the Admin API, the event stream, `akit bt`,
  metrics by category and state; each tracker's announces and the web seeds' state (A288), a
  recheck in place.
- **Touches**: `akit-bittorrent`, `akit-admin`, `akit`, `akit-observe`.
- **fit**: `admin/bittorrent.go`, `admin/btevents.go`, `cli/bt.go`, `bittorrent/{events,inspect,
  metrics}.go`; I203, I210.
- **Status**: done (2026-11-28). See the progress log. Since akio's A287 and A288 (2026-11-29) a
  torrent's trackers come with their state, a recheck is in place and files have priorities; since
  akio's A320 a sequential download and each file's bytes had; `akit bt rss` comes with I159.

### I158 BitTorrent IX: the pages

- **Do**: as fit's I204: the client's and the tracker's pages on the console machinery
  (`akit_roles::pages`), on I157's API.
- **Touches**: `akit-bittorrent`, `akit-admin`.
- **fit**: the workbench's BitTorrent pages; I204.
- **Status**: done (2026-11-29). See the progress log. The pages came with the console's (I91);
  this iteration serves what they call behind the console and gives the assistant fit's
  BitTorrent tools.

### I159 BitTorrent X: RSS and the tracker store instances share

- **Do**: as fit's I207 and I208: RSS auto-download (`rss`), and the tracker's `store` in Redis;
  a private tracker's passkeys once `media_auth` is read (the Streaming and media auth track).
- **Touches**: `akit-bittorrent`, `akit-config`.
- **fit**: `bittorrent/rss*.go`, `bittorrent/tracker/sharedstore`; I207, I208.
- **Status**: done (2026-11-29): a private tracker's passkeys (`auth`, 2026-11-28), RSS
  auto-download and the tracker's shared `store` in Redis. See the progress log.

### Cluster management

fit's I140–I150 (its [cluster guide](https://github.com/lesismal/fit/blob/main/docs/cluster.md),
its [decision 033](https://github.com/lesismal/fit/blob/main/docs/decisions/033-cluster-management.md),
its package `cluster`, `admin/node.go` and `config/cluster.go`), in twelve iterations
([decision 041](decisions/041-cluster-management.md)); fit's I153, the assistant across a cluster,
goes with the AI assistant track, which it needs. One akit, with `admin.cluster`, manages others,
its members: it keeps their URLs and credentials in its store, polls each one's state, and serves
them in the console's Cluster pages, fit's workbench pages as I91 copied them. A member changes as
little as possible: the manager speaks the APIs it already has, its console or its Admin API.
The wire is fit's (decision 041): a member's `GET /node`, `/status` and the console's login answer
as fit's, and the manager's store section `cluster` is fit's document, so that akit and fit members
share a manager of either kind, and an akit and a fit manager open each other's stores. Off by
default: no `admin.cluster`, no Cluster menu, no outgoing calls.

### I130 Cluster I: `admin.node_id`, `admin.cluster` and `admin.cluster_member` in the config

- **Do**: the three read as fit's (`config/cluster.go`, `checkCluster`, `checkClusterMember`, the
  node ID's pattern): `admin.node_id` (1 to 64 of `[A-Za-z0-9._-]`, a letter or digit first);
  `admin.cluster` (`poll_interval` 10s and `timeout` 10s, 1s at least; `max_nodes` 256 up to
  10,000; `max_concurrency` 8 up to 256; `max_response_bytes` 4 MiB, 16 KiB to 64 MiB;
  `link_address`, `link_url` (wss, with `link_address`); `admins`, console users named once, 64
  at most), which needs `admin.console`; `admin.cluster_member` (`manager` a wss URL,
  `fingerprint` 64 hex digits, `token` (`akite1.`, fit's `fite1.` renamed, decision 037) or
  `token_file`). `akit run` refuses each until the iteration that runs it (I131, I132, I139b),
  naming it.
- **Done when**: fit's `config` tests of the three pass ported; the gate's examples are valid;
  the fields marked with `make v1-bless`; the reference regenerated.
- **Touches**: `akit-config`, `akit`, `tests/compat`, `docs/reference`.
- **fit**: `config/cluster.go`, `config/validate.go`; I140, I141, I149.
- **Status**: done (2026-11-27). `akit_config::cluster`; `akit run` refuses `admin.cluster` and
  `admin.cluster_member` naming the iteration (decision row 74). See the progress log.

### I131 Cluster II: what a member needs

- **Do**: fit's I140 on every akit: `GET /node` (and the console's `/api/node`, as I90 routes it):
  a node ID made once (a random UUIDv4) and kept in the store's section `node` (fit's), or in a
  file beside the config (`akit.node-id` beside `akit.json`), or `admin.node_id`; the host name,
  akit's and akio's versions, the start, the running config's version, ETag, time and source, the
  roles running, the schema's version and digest, and fit's capability names for what akit's API
  serves; `GET /schema`. The console's login already answers the CSRF token, and I89 slows failed
  logins as fit's.
- **Done when**: fit's `admin/node_test.go` passes ported: the same ID across restarts with and
  without a store, a file's ID taken into a store, `admin.node_id` winning; the capabilities name
  only what is served; the Account page shows the node.
- **Touches**: `akit-admin`, `akit` (`run`), `docs`.
- **fit**: `admin/node.go`; I140.
- **Status**: done (2026-11-27). `akit_admin::node`. fit's `go_version` is answered empty (decision
  row 71). See the progress log.

### I132 Cluster III: the manager, its members and their state

- **Do**: fit's I141 as a new crate, `akit-cluster`: the store's section `cluster`, fit's document
  (versions 1 to 3 read; what akit does not use yet, groups, templates, rollouts, links, roles,
  kept as it is), a newer one read-only; members with name, labels, URL and access (`console`,
  logged in again on 401; `admin_api`, a bearer token), credentials never answered, logged or
  sent but to their member; TLS by the system's roots, a CA PEM or a pinned SHA-256 (akio-tls's
  `pin_sha256`); `http` only to loopback. A poller, a thread of its own starting calls on akio's asynchronous HTTP client (rule 1), at most
  `max_concurrency` members at once, each every `poll_interval`, reading `/node`, `/status` and,
  where served, `/config/check`, each call within
  `timeout` and `max_response_bytes`; the login backoff and the rate limits as fit's. The console
  module `cluster`: `GET/POST/PUT/DELETE /api/m/cluster/nodes[/<name>]`, `POST
  .../nodes/<name>/test` and `POST /api/test` (the certificate's fingerprint answered for a
  person to confirm), `GET /api/m/cluster/state`, `/audit` and `/me`; the audit log of adds,
  changes and removals.
- **Done when**: fit's `cluster` tests of members, the poller and the API pass ported against
  stand-in members; a manager with an akit member and a fit member (fit built from source) reads
  both, by password and by token; a wrong password, a certificate not trusted, a pin that does not
  match and a member down are told apart; no credential appears in any answer or log; a store
  written by fit's manager opens in akit's and the reverse.
- **Touches**: `akit-cluster` (new), `akit-admin` (`console`), `akit` (`run`), `docs`.
- **fit**: `cluster/{cluster,members,poll,transport,probe,read,call,audit}.go`; I141.
- **Status**: done (2026-11-27). A member's certificate is read by a probe of its own until akio's
  A277; a document with users' roles is read-only until I139. See the progress log.

### I133 Cluster IV: the Cluster pages, the overview and a node's page

- **Do**: fit's I142: the console lists the module `cluster`, so the workbench draws its Cluster
  menu, Overview and Nodes, as I91 copied them; a member's page reads the member through the
  manager (`GET /api/m/cluster/nodes/<name>/read/{node,status,versions,check}`, 8 at once);
  `docs/guides/cluster.md` in both languages.
- **Done when**: in a browser, a member is added, tested, trusted, edited and removed; the
  overview shows each failure mode of I132 and recovers; both languages.
- **Touches**: `akit-cluster`, `akit-admin`, `docs/guides`.
- **fit**: `cluster/read.go`, `app/workbench/web/cluster`; I142.
- **Status**: done (2026-11-27), with I132: the module served, the reads, the guide; checked in a
  browser (Overview, Nodes, a member's page). The menu's later entries answer "no such endpoint"
  until their iterations. See the progress log.

### I134 Cluster V: a member's own pages, opened from the manager

- **Do**: fit's I143: `/api/n/<member>/...` passed on to the member with the stored session, the
  member's schema read from it, writes audited, a member of another schema read-only.
- **Done when**: fit's `passthrough` tests pass ported; every config page reads and saves an akit
  and a fit member.
- **Touches**: `akit-cluster`, `akit-admin` (`console`).
- **fit**: `cluster/passthrough.go`; I143.
- **Status**: done (2026-11-27). fit members' `Fit-Config-Version` and `Fit-Dry-Run` come back as
  akit's names; they open read-only (another schema). See the progress log.

### I135 Cluster VI: groups and operations on many

- **Do**: fit's I144: groups by label selector or by name, with variables; operations (reload,
  rollback, check, purge by key, prefix or tag, test) on a group or a selection, bounded,
  answered per member; `/api/m/cluster/groups`, `/ops`.
- **Done when**: fit's `groups` and `ops` tests pass ported.
- **Touches**: `akit-cluster`, `akit-admin` (`cache`: purge by prefix, fit's `cache.prefix`).
- **fit**: `cluster/{groups,ops}.go`; I144.
- **Status**: done (2026-11-27). akit's `POST /cache/purge` already took `prefixes`; `check`
  answers `unsupported` on akit members until I138 serves `/config/check`. See the progress log.

### I136 Cluster VII: templates

- **Do**: fit's I145: templates owning top-level members and named elements, variables, order,
  each member's sync state, import from a member, compare two; `PUT /node/managed` on members.
- **Done when**: fit's `templates`, `render` and `sync` tests pass ported.
- **Touches**: `akit-cluster`, `akit-admin` (`/node/managed`).
- **fit**: `cluster/{templates,render,sync,text,jsonv}.go`, `admin/managed.go`; I145.
- **Status**: done (2026-11-27). An akit member's secrets are compared redacted, as its API answers
  them (decision 041, 8); members are told after a change at once, one refresh at a time, without
  fit's delay. See the progress log.

### I137 Cluster VIII: rollouts with health gates

- **Do**: fit's I146: a rollout's plan (each member's diff and dry run, its ETag), all at once,
  rolling or canary; after each batch a health gate (reachable, reload succeeded, no new drift, a
  5xx share under a threshold over a window from `/status`'s `requests`); a failed gate rolls the
  batch back (`/rollback/{n}` with `If-Match`); pause, resume, abort; a member changed since the
  plan skipped; kept in the store across a restart.
- **Done when**: fit's `rollouts` tests pass ported, with akit and fit members.
- **Touches**: `akit-cluster`, `akit-admin` (`/status`'s `requests`).
- **fit**: `cluster/{rollouts,rollrun,rollsteer,rolldraft,rollapi}.go`; I146.
- **Status**: done (2026-11-27). The drift gate applies where a member lists `config.check` (fit
  members; akit members from I138); a copy from an akit member keeps each target's own secrets; a
  plan and a run each on a thread of their own (decision 041, 9). See the progress log.

### I138 Cluster IX: drift and alerts

- **Do**: fit's I147: drift against the templates and the member's consistency check (fit's
  `GET /config/check`, which akit serves first here); alert rules, webhooks, silences.
- **Done when**: fit's `alerts`, `alerteval`, `webhooks` and `drift` tests pass ported.
- **Touches**: `akit-cluster`, `akit-admin` (`/config/check`).
- **fit**: `cluster/{alerts,alerteval,alertapi,webhooks,drift}.go`, `admin/drift.go`; I147.
- **Status**: done (2026-11-27). akit's check reads what runs from `/status`'s and `/node`'s
  writers; rules evaluated on events and their own times, not on fit's tick; webhooks signed in
  `X-Akit-Signature` (decision 041, 10). See the progress log.

### I139 Cluster X: users, roles and the audit log

- **Do**: fit's I148: roles per group (viewer, operator, admin), `admin.cluster.admins`, every
  endpoint checked; the audit log of every action, filtered, as JSON lines.
- **Done when**: fit's `roles` and `audit` tests pass ported.
- **Touches**: `akit-cluster`.
- **fit**: `cluster/{roles,audit}.go`; I148.
- **Status**: done (2026-11-27). The manager's own console gated through the cluster module; no
  line diffs in the audit log (decision 041, 11). See the progress log.

### I139b Cluster XI: members behind NAT, linking out

- **Do**: fit's I149: `admin.cluster_member`; the manager's link listener (`link_address`), the
  enrollment tokens (`akite1.`, `akitc1.`; fit's labels on the wire, decision 038's rule), the
  member's Admin API carried over the link.
- **Done when**: fit's `link` tests pass ported; an akit member links to a fit manager and the
  reverse.
- **Touches**: `akit-cluster`, `akit-roles` (`linktoken`), `akit`.
- **fit**: `cluster/{linkserver,linkmember,linkproto,enroll}.go`, `admin/clusterlink.go`; I149.
- **Status**: done (2026-11-28). fit's protocol byte for byte; a token is written with the
  member's own prefix across akit and fit; the Admin API answers the link's calls through a
  loopback hop until akio's A306 (decision 041, 12; decision row 93). See the progress log.

### I139c Cluster XII: metrics, logs and certificates across members; `akit cluster`

- **Do**: fit's I150: series from each poll, the members' logs tailed (`GET /logs/recent` on
  members), the certificate inventory; `akit cluster` in the CLI through the manager's Admin API.
- **Done when**: fit's `insight`, `logtail` and `adminapi` tests pass ported; the CLI drives a
  rollout end to end.
- **Touches**: `akit-cluster`, `akit-admin` (`/logs/recent`), `akit` (`cluster`).
- **fit**: `cluster/{insight,logtail,adminapi}.go`, `cli/cluster.go`, `admin/logsrecent.go`; I150.
- **Status**: done (2026-11-28). fit's formats: `GET /logs/recent` and its ring, the series, the
  inventory, the cursor and the Admin API's `/cluster/...` (on the Admin API alone, acting as
  `Admin API`); `akit cluster` reads a fit manager too (decision 041, 13). See the progress log.

### AI assistant

fit's I124–I130 and I152–I154 (fit's chapter [AI assistant in the
workbench](https://github.com/lesismal/fit/blob/main/docs/dev-plan.md#ai-assistant-in-the-workbench),
its [decision 031](https://github.com/lesismal/fit/blob/main/docs/decisions/031-assistant.md), its
packages `assistant`, `assistant/model` and `assistant/mcp`, and `config/assistant.go`), in ten
iterations, I160–I169 ([decision 044](decisions/044-assistant.md)). The console gains fit's
assistant: a chat panel beside every page that reads what the running akit does, through the Admin
API in process, explains it, and drafts changes, into the open page as an unsaved draft or as a
checked proposal that a person applies with a click and a confirm; nothing is ever applied without
a person. It is a client of the model APIs its settings name (a hosted API with its key, a local
server, or this akit's own `llm.proxy`), never a model of its own, and its MCP server lets outside
agents use the same tools. The pages are fit's workbench's module `ai`, which I91 copied with the
rest; the wire is fit's (decision 044, 3): the module's API, the chat's Server-Sent Events, the
store's section `assistant` and its siblings, and the MCP protocol, so that the pages run
unchanged, a store moves between akit and fit, and an MCP client of either reaches both. Off by
default: no `admin.assistant`, no module `ai`, nothing sent anywhere. The tests talk to stand-ins
of the model APIs on port 0, never to a real API or with a real key.

### I160 The assistant I: `admin.assistant` in the config, its settings and keys in the store, the module `ai`

- **Do**: decision 044. `admin.assistant` read with fit's fields, defaults, bounds and checks
  (`config/assistant.go`: `providers` of eight kinds, `default_model`, `params`, `limits`, `data`,
  `users`, `default_level`, `mcp`), needing `admin.console`, no longer refused as not supported
  yet. A new crate, `akit-assistant`: the settings, `admin.assistant`'s until the Settings page
  saves and the store's from then on (the section `assistant`, fit's `{"settings", "keys"}`); the
  keys written once, shown masked, never answered, logged or exported. The console module `ai`,
  made by `admin.console` beside the config's own (`GET /api/workbench` lists it), with `GET` and
  `PUT /api/m/ai/settings` (409 without a store, 412 for a stale version, fit's errors by path).
- **Done when**: fit's `config/assistant_test.go` and the settings' tests of
  `assistant/assistant_test.go` pass ported; a key appears in no answer, log line or export; a
  store whose section fit wrote opens in akit with its settings and keys, and the reverse; the
  gate's examples are valid; the fields marked with `make v1-bless`; the reference regenerated.
- **Touches**: `akit-config`, `akit-assistant` (new), `akit-admin` (`console`), `akit` (`run`),
  `tests/compat`, `docs`.
- **fit**: `config/assistant.go`, `assistant/assistant.go`; I124.
- **Status**: done (2026-11-28). `akit_config::assistant`, the crate `akit-assistant`; the
  section checked against fit's own code both ways (`tests/fitassistant`). See the progress log.

### I161 The assistant II: the model client and the provider test

- **Do**: fit's `assistant/model` on akio-http's asynchronous client (rule 1), on the listeners'
  engine: for each kind the request (system prompt, messages, tools, params) and the streamed
  answer (SSE, NDJSON for Ollama) parsed as it arrives into text, thinking and tool calls, with
  the usage the API counts; bounded as fit's (a line or an event 1 MiB, the answer
  `max_stream_bytes`, 64 tool calls, a failed answer's message 8 KiB) and by the provider's
  connect, first-byte, idle and total timeouts; tried again at once, only before any answer and
  only for a connection that failed or closed (decision row 100); a cancel closes the call's
  connection; a key only over https or to loopback, masked in every error. `llm_proxy` on
  `llm.proxy.api`'s port on loopback, its certificate pinned. `POST /api/m/ai/providers/test` (4 at
  once, 15 s for the list, 30 s for the call).
- **Done when**: fit's model tests (`codec`, `kinds`, `edge`, `call`) pass ported against stand-ins
  of each API on port 0, a tool call round-tripping for each kind; an `llm_proxy` provider answers
  through akit's own `llm.proxy`, hub and node whose upstream is a stand-in; a slow, cut or
  oversized stream is bounded and failed; a key appears in no error.
- **Touches**: `akit-assistant`, `akit-admin`, `docs`.
- **fit**: `assistant/model`, `assistant/internal/fakeapi`; I124.
- **Status**: done (2026-11-28). `akit_assistant::model`, `akit_assistant::standin`; an
  `llm_proxy` provider is called at the port `llm.proxy`'s API is bound to. See the progress log.

### I162 The assistant III: the chat and the read tools

- **Do**: fit's I125: the agent loop and its context (the system prompt, the page context, the
  budget with cut results and summarized turns, `ask_user`); the tool registry and the read tools,
  run on a pool of the assistant's own against the Admin API in process; redaction of every
  result; a bounded ring of akit's own log for `log_tail`; `POST /api/m/ai/chat` as Server-Sent
  Events, fit's events, the model's stream held while the browser's unsent bytes are over a
  watermark (decision row 102); `POST /api/m/ai/chat/stop`; conversations per user in the store's
  sections `assistant.chats.<hash>`, bounded; `GET /api/m/ai/tools` and `/conversations`.
- **Done when**: fit's chat and read tools' tests pass ported against a scripted stand-in model; no
  secret reaches a recorded request; a browser that reads slowly bounds a long answer's memory;
  the panel works in a browser.
- **Touches**: `akit-assistant`, `akit-admin`, `akit-observe` (the log's ring), `docs`.
- **fit**: `assistant/{chat,prompt,registry,tools_read,redact,conversations,admincall}.go`; I125.
- **Status**: done (2026-11-28), but for `log_tail`, `access_log_sample` and `adapt_convert`,
  split into I162b. See the progress log.

### I162b The assistant III b: the logs' tools and the converter

- **Do**: fit's `log_tail` on the ring of akit's own log that I139c keeps for `GET /logs/recent`
  (1000 messages of 2 KiB, by logger, level and text, behind `data.send_logs`), `access_log_sample` from the end of the access
  log's file (512 KiB, behind `data.send_access_log`), and `adapt_convert` through `akit adapt`'s
  converters.
- **Done when**: fit's tests of the three pass ported; nothing of the logs reaches a model with
  their settings off.
- **Touches**: `akit-assistant`, `akit-admin`, `docs`.
- **fit**: `assistant/tools_read.go`, `logs/ring.go`; I125.
- **Status**: done (2026-11-28), on I139c's `akit_observe::logger::ring`. See the progress log.

### I163 The assistant IV: proposals, levels and the audit log

- **Do**: fit's I126: the propose tools adding steps to one pending proposal a conversation, its
  diff in `.conf`, YAML and JSON and its validation; Apply, after the dialog's confirm, as the
  user with `If-Match` through the Admin API in process (`PUT /config/text?members=`,
  `/config/reconcile`, `/rollback/{n}`, `/cache/purge`); the levels checked on every tool and
  apply; the audit log in the store's section `assistant.audit`; `/api/m/ai/proposals` and
  `/audit`.
- **Done when**: fit's proposal, apply and audit tests pass ported.
- **Touches**: `akit-assistant`, `akit-admin`, `docs`.
- **fit**: `assistant/{proposals,apply,audit,jsontree,linediff}.go`; I126.
- **Status**: done (2026-11-28). The apply's change goes to the control thread through
  `akit_assistant::Api::change`, answered without the assistant waiting; see the progress log.

### I164 The assistant V: skills

- **Do**: fit's I127: the skill format (Markdown with front matter), fit's built-in skills
  embedded with akit's names, user skills in the store's section `assistant.skills`, the Skills
  page's API, `/name`, the catalog and `skill_load`.
- **Done when**: fit's skills tests pass ported.
- **Touches**: `akit-assistant`, `docs`.
- **fit**: `assistant/{skills,skillstore,chatskill}.go`, `assistant/skills`; I127.
- **Status**: done (2026-11-28). The built-in skills naming tools akit has not yet run once
  I167–I169 bring them; see the progress log.

### I165 The assistant VI: Ask AI, migration and review

- **Do**: fit's I128 (the pages' buttons are I91's; the server's bounds of what they send) and I129:
  `migrate` through `akit adapt`'s converters first, `security-review`, the evaluation set run by
  `make assistant-eval` against a model the environment names, never in CI, and in CI against
  recorded answers.
- **Done when**: fit's evaluation and migration tests pass ported against recorded answers.
- **Touches**: `akit-assistant`, `akit-config` (`adapt`), `Makefile`, `docs`.
- **fit**: `assistant/{eval_test,migrate_test,eval_check_test}.go`, `assistant/testdata/eval`; I128,
  I129.
- **Status**: done (2026-11-28); see the progress log.

### I166 The assistant VII: the MCP server

- **Do**: fit's I130: `admin.assistant.mcp`, `/mcp` on the console's address (Streamable HTTP,
  fit's protocol revisions), the registry's tools, the skills as prompts and the config, status,
  versions, schema and reference as resources (`akit://`, decision row 101); MCP tokens kept hashed
  in the store's section `assistant.mcp`, their levels, addresses and bounds; the audit log's
  source `mcp`.
- **Done when**: fit's `assistant/mcp` tests pass ported; an MCP client of the protocol lists and
  calls akit's tools and fit's, and a proposal made over MCP applies only in the console.
- **Touches**: `akit-assistant`, `akit-admin`, `docs`.
- **fit**: `assistant/mcp`; I130.
- **Status**: done (2026-11-28); see the progress log.

### I167 The assistant VIII: edits on the page

- **Do**: fit's I154: the level `edit`, `page_get`, `page_edit` and `page_revert` sent to the open
  page over the chat's stream and answered with `POST /api/m/ai/chat/page`; never a submit.
- **Done when**: fit's page tools' tests pass ported; the pages draw the draft in a browser.
- **Touches**: `akit-assistant`, `docs`.
- **fit**: `assistant/pagetools.go`; I154.
- **Status**: done (2026-11-28); see the progress log.

### I168 The assistant IX: the media library's tools and skills

- **Do**: fit's I152 on akit's media library (I140–I149): `media_library_search`,
  `media_item_get`, `channels_status`, `playback_sessions` and the media propose tools, the
  skills `vod-setup`, `channel-scheduler`, `library-health` and `playback-troubleshoot`.
- **Done when**: fit's media tests of the assistant pass ported.
- **Touches**: `akit-assistant`, `akit-media`, `docs`.
- **fit**: `assistant/{tools_media,proposals_media}.go`; I152.
- **Status**: done (2026-11-29); see the progress log.

### I169 The assistant X: across a cluster

- **Do**: fit's I153 on `akit-cluster`: `cluster_members`, `cluster_templates`,
  `cluster_rollouts`, the read tools' `member` argument through the manager's session, the propose
  tools as rollout plans and operations a person starts on the Cluster pages; the narrower of the
  assistant's level and the manager's role wins; the manager's `GET /api/m/cluster/me` answers the
  user's level of the assistant (empty until then). `cluster_metrics`, `cluster_log_tail` and
  `cluster_certs` read I139c's series, logs and inventory, and answer that they are not there
  before it.
- **Done when**: fit's `assistant/cluster_test.go` passes ported against stand-in members.
- **Touches**: `akit-assistant`, `akit-cluster`, `docs`.
- **fit**: `assistant/tools_cluster.go`, `cluster/assistant.go`; I153.
- **Status**: done (2026-11-29); see the progress log.

### Sync

fit's I163–I194 and I211–I222 (its [decision 036](https://github.com/lesismal/fit/blob/main/docs/decisions/036-sync.md),
its package `sync` and `config/sync.go`): pipelines that move records from a source through
transforms to sinks, as Filebeat, Canal, Debezium and DataX do, with at least once delivery proved
by a checkpoint. fit's principles bind akit too, in their order: nothing is lost (a position is
saved only once every sink has acknowledged every record up to it, never inside a transaction);
everything bounded (the queue in records and bytes, a batch in records, bytes and time); off the
I/O threads (rule 1: a pipeline's dispatcher runs on a thread of its own, its checkpoint file is
written there, its connectors' network on akio's asynchronous clients); wire protocols written in
Rust, no drivers (rule 20 holds them to a decision note when one is wanted); one record model, with
fit's canonical JSON form, so that a record, a checkpoint and a dead letter read the same in fit
and akit; off by default. A new crate, `akit-sync`, holds the runtime and the test connectors;
each family of connectors gets a crate of its own (`akit-sync-mysql` and the like) when it starts,
so that sessions working on different connectors do not touch the same files.

The iterations follow fit's, one akit iteration for each of fit's, in fit's order. Each is written
out in full here when it starts, from fit's section; the table holds the rest. fit's benchmarks
(its I193 and the benchmark half of I222) are the maintainer's benchmark tasks (rule 30): their
iterations port the harness and leave the runs to those tasks.

| akit | fit | What |
| --- | --- | --- |
| I170 | I163 | decision 036; records, pipelines and checkpoints |
| I171 | I164 | the built-in transforms |
| I172, I172b | I165, I165b | WASM plugins for sync: transforms, codecs and connectors, on akio-wasm |
| I173 | I166 | files as a source and a sink |
| I174 | I167 | batch jobs, as DataX runs them |
| I175 | I168 | Elasticsearch and OpenSearch as a sink |
| I176 | I169 | Elasticsearch and OpenSearch as a source |
| I177 | I170 | ClickHouse as a sink and a source |
| I178 | I171 | HTTP as a source and a sink |
| I179 | I172 | a MySQL client: connections, authentication and queries |
| I180 | I173 | the MySQL binlog: events and values |
| I181 | I174 | MySQL and MariaDB as a source |
| I182 | I175 | the MySQL snapshot and its hand-over to the binlog |
| I183 | I176 | MySQL and TiDB as a sink |
| I184 | I177 | a PostgreSQL client |
| I185 | I178 | PostgreSQL as a source |
| I186 | I179 | the PostgreSQL snapshot |
| I187 | I180 | PostgreSQL as a sink |
| I188 | I181 | a MongoDB client: BSON and OP_MSG |
| I189 | I182 | MongoDB as a source |
| I190, I190b | I183, I183b | MongoDB as a sink; one set of MongoDB connection params |
| I191 | I184 | a Kafka client |
| I192, I192b | I185 | Kafka as a source and a sink; its change-event codecs and TiDB through TiCDC |
| I193 | I186 | Redis as a source and a sink |
| I194 | I187 | S3 and compatibles as a source and a sink |
| I195, I195b | I188, I188b | the Admin API and `akit sync`; connection tests |
| I196 | I189 | metrics, logs and dead letters |
| I197 | I190 | the console's Sync pages |
| I198 | I191 | exactly once into transactional sinks |
| I199 | I192 | the interoperability and recovery matrix |
| I200 | I193 | the benchmarks' harness (the runs are the maintainer's) |
| I201 | I194 | Sync's documentation and examples |
| I202 | I211 | RabbitMQ as a source and a sink |
| I203 | I212 | NATS JetStream as a source and a sink |
| I204 | I213 | Apache Pulsar as a source and a sink |
| I205 | I214 | MQTT as a source and a sink |
| I206 | I215 | a SQL Server client: TDS, authentication and queries |
| I207 | I216 | SQL Server as a source |
| I208 | I217 | SQL Server as a sink |
| I209 | I218 | Doris and StarRocks as a sink and a source |
| I210 | I219 | Loki and OpenTelemetry logs as sinks |
| I211 | I220 | InfluxDB and TDengine as sinks |
| I212 | I221 | vector databases as sinks: Milvus and Qdrant |
| I213 | I222 | the second round in the matrix and the docs |

### I170 Sync I: records, pipelines and checkpoints

- **Do**: fit's decision 036 and I163 in a new crate `akit-sync`: the record and its typed values,
  with fit's canonical JSON form; `sync` in the config (`state_dir` and `pipelines`: the source,
  transforms, sinks, `mode` `stream` or `once`, `on_error` `stop`, `skip` or `dead_letter`, the
  queue and batch bounds, `retry`, `checkpoint_interval`), read as strictly as the rest, its
  connectors modules of `sync.sources`, `sync.sinks` and `sync.transforms` in the registry; the
  runtime: a source feeds the queue, transforms run in order, each sink batches by records, bytes
  and time and acknowledges; acknowledgements move a watermark of contiguous positions that never
  falls inside a transaction; the checkpoint written to `<state_dir>/<pipeline>.json` (a temporary
  file, `fsync`, rename) at most every `checkpoint_interval` and when the pipeline stops, and the
  pipeline starting from it; retries with backoff, then `on_error`; the `generate` source and the
  `memory` and `stdout` sinks; the `sync` role run by `akit run` (I100's host), a reload adding,
  removing and restarting only the pipelines whose settings changed. A dispatcher thread a
  pipeline, the source and sinks on threads of their own where they block; nothing on an I/O
  thread.
- **Done when**: fit's `sync` tests of I163 pass ported: records from `generate` to two sinks and
  the checkpoint the minimum both acknowledged; a sink failing mid-batch, a crash between a write
  and a checkpoint, and crashes at fit's six named points lose nothing and replay only after the
  checkpoint; a checkpoint never inside a transaction; a full queue stops the source, memory within
  the bounds under a stalled sink; `once` stops at the source's end with its checkpoint written;
  `dead_letter` writes the record and its error; a reload restarts only changed pipelines. fit's
  checkpoint files read by akit and akit's by fit.
- **Touches**: `akit-sync` (new), `akit-config` (`sync`), `akit-roles`, `akit`, `tests/compat`,
  `docs/reference`.
- **fit**: `sync/record.go`, `json.go`, `pipeline.go`, `checkpoint.go`, `connector.go`,
  `deadletters.go`, `config/sync.go`; I163.
- **Status**: done (2026-11-29); see the progress log.

### I171 Sync II: the built-in transforms

- **Do**: fit's I164: `filter`, `route`, `fields`, `key`, `cast`, `mask` and `envelope`, each a
  module of `sync.transforms`, chained in order, a record copied once a chain; a `key` built from a
  field an earlier transform removes refused when the config is checked.
- **Done when**: fit's `sync/transform_test.go` passes ported.
- **Touches**: `akit-sync`, `docs/reference`.
- **fit**: `sync/transform*.go`; I164.
- **Status**: done (2026-11-29).

### I172 Sync III: WASM plugins for sync

- **Do**: fit's I165, and what of its I165b is not a benchmark: the transform, codec, source and
  sink `wasm`, a WebAssembly plugin each, on akio-wasm's `InstancePool` (akio ADR-125), never an
  I/O thread. The host module `akit_sync` beside the request ABI's `akit`, fit's `fit_sync`
  renamed as decision 037 renames fit's request ABI (exports `akit_sync_transform`,
  `akit_sync_decode`, `akit_sync_encode`, `akit_sync_poll`, `akit_sync_write`, `akit_sync_form`;
  no fit alias); its host functions (`input`, `record_emit`, `records_emit`, `fail`, `output`,
  `checkpoint`, `http_request`, `http_response`, `http_header`, `sleep`) and the request ABI's
  `request_get(5)` and `log` in a sync call. A batch interface beside the per-record one
  (`BatchTransform`, `Transform::as_batch`), the dispatcher putting what it holds through the
  transforms one transform at a time (fit's `stages`); a transform's records split into calls of
  `batch_records`, run on `instances` at once, a call that fails failing each of its records,
  which `on_error` takes. `Codec` and the namespace `sync.codecs` (a `Registry` entry), whose
  `wasm` waits for a connector that takes a codec (I173). A source's poll a unit (its records'
  transactions and positions cleared, the next checkpoint on its last); a sink's earliest failed
  record its `WriteError`'s index. A connector's HTTP through akio's asynchronous client on the
  role's engine (`Registry::engine`), to the hosts `allow_hosts` names, the plugin's call waiting
  on the pool's thread within its deadline; HTTP and `sleep` refused to a transform's or a
  codec's plugin. Every call bounded in time (a deadline that traps), memory, what it hands back
  and what a response hands it. fit's binary record form (`akit_sync::binary`, byte for byte
  fit's `sync/binary.go`), negotiated per plugin by `akit_sync_form`, records handed back read
  from one copy, parts handed back unchanged taken from the batch's record. The `wasm` params in
  `akit-config` (`sync/wasm.rs`); fit's test plugin built for akit's ABI by
  `tools/plugin-guest.sh` (`crates/akit-sync/tests/guests/sync-akit.wasm.gz`).
- **Done when**: fit's `plugin/wasm/sync_test.go`, `syncabi_test.go`, `syncbinary_test.go` and
  `sync/binary_test.go` pass ported, each test of fit's guest in both forms: a transform drops,
  changes, splits and routes records, in one call or several on several instances, every part
  and value crossing unchanged; a codec reads a line format of its own from a file and writes it
  back; a source reads a paged HTTP API into a sink plugin that posts it back, and resumes from
  its checkpoint after a restart; a plugin past its time or memory, trapping, or calling a host
  not allowed fails the batch, which stops the pipeline with `on_error: stop` and leaves the
  checkpoint where it was; each misuse of the ABI fails its call alone, never the process.
- **Touches**: `akit-sync` (`wasm`, `binary`, `stages`, `connector`), `akit-config`
  (`sync/wasm.rs`), `tools/plugin-guest.sh`, `tests/compat`, `docs/reference`.
- **fit**: `plugin/wasm/sync.go`, `syncmodules.go`, `plugin/wasm/guest/sync.go`,
  `plugin/wasm/testdata/sync`, `sync/binary.go`, `sync/stages.go`, `sync/codec.go` (the
  interface); I165, I165b.
- **Status**: done (2026-11-29); see the progress log. akio request A327 (one job of a pool
  stopped alone) has a stopgap.

### I172b Sync III b: the WASM transform's benchmark

- **Do**: fit's I165b's benchmark half, the maintainer's (rule 30): `BenchmarkSyncTransform`'s
  twin for akit, a `wasm` transform renaming the namespace against the built-in `route` doing the
  same, per record, batches of 64 and 256, one instance and four, binary form and JSON, with the
  host's allocations a record; a pipeline through it. TinyGo and Rust guests (fit's I165b
  decisions 1-5, 10, 11) when the benchmark needs them.
- **Done when**: the benchmark host's numbers are recorded in the benchmark status table, against
  fit's (its decision 14 of I165b: the gap accepted, plugins being for what the built-ins cannot
  do).
- **Touches**: `akit-sync` (a bench), `bench/`.
- **fit**: `plugin/wasm/sync_test.go` (`BenchmarkSyncTransform`); I165b.
- **Status**: the harness done (2026-12-01; decisions 349-350): `akit-sync`'s bench
  `sync_transform` (`cargo bench -p akit-sync --features bench --bench sync_transform`) and
  [`bench/sync-transform.sh`](../bench/README.md#the-wasm-transforms-cost), which runs it and fit's
  `BenchmarkSyncTransform` on the benchmark host. The run, and its numbers in the
  [benchmark status](#benchmark-and-optimization-status), are the maintainer's (rule 30). The
  plugin is fit's Go build alone: TinyGo and Rust guests wait for a run that asks for them.

### I173 Sync IV: files as a source and a sink

- **Do**: fit's I166 in a new crate, `akit-sync-file`, the first connector crate: the source
  `file` tails paths and globs, scanned each `scan_interval`; each file known by its device,
  inode and a fingerprint (FNV-1a) of its first `fingerprint_bytes`, so a rename is followed and a
  reused inode is a new file; truncation starts the file again, a copy taken before a truncation
  is read on from where its original was (the original's head, offset and key kept a while), a
  file deleted while read is finished first; lines up to `max_line_bytes`, cut and counted past
  it; a partial last line held until it ends or `close_after` passes; multiline events by a start
  pattern; at most `max_open_files` open and `max_files` known; the checkpoint every file's
  identity, fingerprint, offset and key, byte for byte fit's; records keyed by the file's device,
  inode and first line's hash, and the line's offset. The sink `file` writes records as lines (a
  codec or a template) through the process's log files (akit-observe's file sink, I81:
  rotation, retention, gzip), a batch acknowledged once written and synced
  (`LogFile::write_sync`). The codecs `line`, `json` and `csv` in `akit-sync`, for every
  connector that takes one, and a connector's `codec` (those, `wasm`, or one of the registry's)
  in akit-config (`sync/codec.rs`); the connector's params in `sync/file.rs`. Connector crates
  join the role's modules by their `register`, which `akit::sync_registry` calls; `akit run`
  runs the role with them.
- **Done when**: fit's `sync/file` tests and `sync/codec_test.go` pass ported: a tail across rename
  rotation, copy-and-truncate and deletion, with crashes at random points, loses and repeats no
  line; ten thousand files read with 64 open; a line past the limit cut and counted; the sink
  rotates as the log does; a file sink's records read back by a file source. fit-examples' sync
  configs with files pass `akit validate` or fail only for other fields.
- **Touches**: `akit-sync-file` (new), `akit-sync` (`codec.rs`, `Registry::source_of`,
  `sink_of`, `codec_of`, `role`), `akit-config` (`sync/file.rs`, `sync/codec.rs`),
  `akit-observe` (`Files::process`, `LogFile::write_sync`), `akit`, `tests/compat`,
  `docs/reference`.
- **fit**: `sync/file`, `sync/codec.go`; I166.
- **Status**: done (2026-11-29); see the progress log.

### I174 Sync V: batch jobs, as DataX runs them

- **Do**: fit's I167. A pipeline of `mode: "once"` is a job: a source that can split its snapshot
  (a `Chunker`, `Source::chunker`) plans its chunks when the job starts, the plan kept in the
  checkpoint, and the chunks are read `job.max_parallel` at a time (4 by default, at most 256),
  each on a reader thread of the job's; a sink that takes parallel writes
  (`Sink::parallel_writes`) gets as many writers, a chunk's records going to its reader's writer,
  any other record to the one its key's FNV-1a hash picks. The job's position is fit's
  (`{"done": "0-41,43", "at": [...]}`), carried by a chunk's last record and one in every 100, so
  through the watermark a chunk is done only once every sink has all its records; snapshot
  records lose their transactions. The progress (`started`, `finished`, `read`, `written`,
  `failed`, `rows`, `eta`, `chunks_done`, the plan) is the checkpoint's `job`, byte for byte
  fit's, read and written; the status shows it live, and `next` while a job waits. A finished job
  does not run again by itself; a schedule (`job.schedule`, cron's five fields or a descriptor, in
  `job.time_zone`) or `akit sync run` starts a new one, a chunked source from its start, any other
  from where the last ended; runs never overlap, times missed are not made up, a job interrupted
  goes on at once. `akit sync run [-c config]... [--once] <pipeline>` runs one pipeline on its
  own and exits with fit's codes. The `generate` source's `chunk_records` splits its records, and
  the `memory` sink takes parallel writes, for trying jobs out.
- **Done when**: fit's `sync/job_test.go`, `internal/cron`'s tests and `cli`'s `TestSyncRun` pass
  ported: a job copying a million records in chunks, killed half way at one of the six crash
  points, finishes on restart without reading its finished chunks again; a parallel sink's writers
  each get one reader's runs of keys; a queue smaller than a batch still finishes; failed records
  counted, a finished job not run again until asked; schedules by a fake clock never overlap; the
  command exits 0, 3 with the failed records' count, 1 or 2 as fit's; `job` and `chunk_records`
  are read, and the checkpoint's `job` is fit's bytes.
- **Touches**: `akit-sync` (`job.rs` new: the progress, the chunks' readers, ranges, lanes,
  `Clock`; `connector.rs`: `Chunker`, `Chunk`, `Sink::parallel_writes`; `pipeline.rs`: writers by
  sink, the progress in the checkpoint; `runtime.rs`: the job's start, schedules,
  `run_pipeline`; `checkpoint.rs`; `testconn.rs`), `akit-config` (`sync.rs`: `Job`,
  `chunk_records`; `sync/cron.rs` new), `akit` (`sync_cli.rs`: `akit sync run`), `tests/compat`,
  `docs/reference`.
- **fit**: `sync/job.go`, `sync/connector.go` (`Chunker`, `ParallelSink`), `internal/cron`,
  `cli/sync.go`; I167.
- **Status**: done (2026-11-30); see the progress log.

### I175 Sync VI: Elasticsearch and OpenSearch as a sink

- **Do**: fit's I168 in a new crate, `akit-sync-elasticsearch`: the sink `elasticsearch`
  (OpenSearch through the same, told apart by the root endpoint's `version.distribution`) writes
  records with `_bulk` through akio's asynchronous HTTP client, on the role's engine
  (`Registry::engine`), or on an engine of the sink's own made at the first write when there is
  none (`akit sync run`, fit's decision 13), the writer's thread waiting for the answer and giving
  up once its `Ctx` is done. Inserts and updates are `index` (or `create`, a 409 written) of the
  row as a plain JSON document, deletes `delete` (a 404 written), DDL acknowledged and not
  written; the `_id` is the key (one value's text, several joined by `:` with `\` and `:`
  escaped, bytes in base64, at most 512 bytes), the index the namespace or a template
  (`{namespace}`, `yyyy`, `yy`, `MM`, `dd`, `HH` of the commit time in `time_zone`); `routing` a
  field of the row or the key, `pipeline` on the bulk's URL; the action line written as Go's
  `json.Marshal` writes fit's, so the bulks are fit's bytes. Bulks of at most `max_request_bytes`
  (8 MiB), the answer read with `filter_path`, at most 64 MiB. Each item's result read: 429 and
  5xx sent again alone with a backoff from 200 ms doubling to 30 s, taking the later items of the
  same document with them, a 429 for as long as it lasts (backpressure; a warning each 30 s it
  lasts), a 5xx five times; any other refusal (a mapping error) a permanent error at its record,
  which `on_error` takes at once; a whole bulk's 429 waited out alike. `urls` in turn (failover on
  a connection's error, a timeout, 502, 503, 504); basic authentication or an API key from the
  environment (OpenSearch refused one), TLS with `ca_file`, `cert_file` and `key_file`,
  `server_name`, the check never off; every request bounded by `timeout` (connecting by 10 s at
  most). The sink takes parallel writes (I174). The params in akit-config
  (`sync/elasticsearch.rs`); the source `elasticsearch` stays refused as not supported yet until
  I176 (done).
- **Done when**: fit's `sync/elasticsearch` sink tests pass ported against a stand-in cluster
  (inserts, updates and deletes replayed converge; one bad document fails only its record,
  permanently; items sent again keep a document's last write last; a 5xx that lasts fails the
  write at its record; 429s to bulks and items waited out, warned of once they last, ended by the
  pipeline's stop; failover and bulks split by size; OpenSearch's API key refused; a pipeline
  skipping a refused document without retries; the connection's and the bulk's failures), the TLS
  options against an akio TLS server, and fit's interop tests (`test/sync`) ported, `#[ignore]`d,
  for real clusters named by `AKIT_SYNC_ES_URL` and `AKIT_SYNC_OS_URL`.
- **Touches**: `akit-sync-elasticsearch` (new), `akit-config` (`sync/elasticsearch.rs`,
  `sync.rs`), `akit` (`sync_registry`), `tests/compat`, `docs/reference`.
- **fit**: `sync/elasticsearch` (`client.go`, `sink.go` and their tests),
  `test/sync/elasticsearch_test.go`; I168.
- **Status**: done (2026-11-30); see the progress log.

### I176 Sync VII: Elasticsearch and OpenSearch as a source

- **Do**: fit's I169 in `akit-sync-elasticsearch`, sharing I175's `Conn`: the source
  `elasticsearch` reads the documents of an index pattern (a name, an alias, a pattern, several
  joined by commas). A snapshot through a point in time with `search_after` on `_shard_doc`
  (Elasticsearch, 7.12 and later) or `_id` (OpenSearch, 2.4 and later, which opens points in time
  at `/_search/point_in_time` and answers `pit_id`; a pattern matching no index read as empty once
  `_count` says so); then, when `cursor` names a field (date, date_nanos, a number or keyword,
  learnt from `_mapping/field`, asked again while no index maps it), polling by it every
  `poll_interval` with `gte` the last value and the `_id`s read at it excluded (`must_not` `ids`),
  past `MAX_EQUAL_IDS` (1,000) at one value the rest of it read at once through a point in time;
  a date cursor's polls stay `delay` (2 s, whole seconds) behind the cluster's `now`. `snapshot`
  `pit` (every document, then polling from the cursor's highest value asked before the snapshot),
  `cursor` (only the documents with the cursor, in its order, resumable) or `none`. A record's
  namespace is the document's `_index`, its key `{"_id": ...}`, its after the `_source` read by
  the `json` codec's rules (`parse_plain`, I173); snapshot records are inserts, polled ones
  updates unless `_version` is 1, a date cursor's value their commit time. Deletes are not seen:
  `deleted_field` turns a document into a delete. The checkpoint is fit's bytes: `{"done":true}`
  without a cursor, `{"cursor":<the last sort value>,"ids":[...],"past":true}` with one. In a job
  (mode `once`) without a cursor the source is a `Chunker` (I174): `chunk_documents` (100,000) a
  chunk by `_count`, at most 1,024, each a slice of the `_id`'s hash read through a scroll of its
  own. Pages of `page_size` (1,000, at most 10,000) halved while answers pass `max_page_bytes`
  (8 MiB) and doubled back under a quarter of it, an answer past the client's 64 MiB asked again
  for half; 429s waited out with the sink's backoff; a search timed out or failed on a shard fails
  the run; points in time and scrolls kept `keep_alive` (5 m) and closed when they end or fail,
  within 10 s of their own. The params in akit-config (`sync/elasticsearch.rs`,
  `Source::Elasticsearch`), no longer refused as not supported yet.
- **Done when**: fit's `sync/elasticsearch` source tests pass ported against a stand-in cluster (a
  snapshot complete and in order on both distributions; polls picking up changes during it,
  several at one value across pages; values shared past a position's `_id`s drained once; a
  restart from each position without gaps; a point in time or scroll gone; shard failures,
  refusals, busy clusters, failover, connections dropped; page sizes adapting to bytes and to the
  client's bound; `deleted_field`; the cursor's bounds and mapping; a job's slices through a
  pipeline, each document once), and fit's interop tests (`test/sync/source_test.go`) ported,
  `#[ignore]`d, for the clusters `AKIT_SYNC_ES_URL` and `AKIT_SYNC_OS_URL` name
  (`AKIT_SYNC_SOURCE_DOCS` documents, 100,000 by default).
- **Touches**: `akit-sync-elasticsearch` (`source.rs`, `conn.rs`), `akit-config`
  (`sync/elasticsearch.rs`, `sync.rs`), `tests/compat`, `docs/reference`.
- **fit**: `sync/elasticsearch/source.go` and its tests (`source_test.go`, `edges_test.go`,
  `client_test.go`), `test/sync/source_test.go`; I169.
- **Status**: done (2026-11-30); see the progress log.

### I177 Sync VIII: ClickHouse as a sink and a source

- **Do**: fit's I170 in a new crate, `akit-sync-clickhouse`, over ClickHouse's HTTP interface
  through akio's asynchronous client, as I175's (the role's engine, or one of the connection's own
  made at the first request; the writer's or reader's thread waiting for the answer, giving up
  once its `Ctx` is done; every request bounded by `timeout`, 60 s, connecting by 10 s at most, an
  answer by 64 MiB, no redirects). `Conn`: `urls` in turn from the one that answered last
  (failover on a connection's error, a timeout, 502, 503, 504), basic authentication with
  `password_env`, TLS with `ca_file`, `cert_file`, `key_file` and `server_name`, `database`,
  `settings` sent with every query, ClickHouse's error code read from
  `X-ClickHouse-Exception-Code`. The sink `clickhouse`: each run of a batch's records for one
  table (the `table` template, `{namespace}`) an `INSERT ... FORMAT JSONEachRow` of the rows as
  plain JSON with `date_time_input_format=best_effort` and an `insert_deduplication_token` (`fit-`
  and 40 hex digits of a SHA-256 of the table, the first and last positions and the count, fit's
  bytes), runs bounded by `max_request_bytes` (8 MiB); inserts, updates and messages the row with
  `_version` (the commit time in Unix nanoseconds, 0 without one, or `version_field`'s value) and
  `_deleted` 0, a delete the row as it was (or the key) with `_deleted` 1, for a
  `ReplacingMergeTree(_version, _deleted)` read with `FINAL`; `deletes: "delete"` as lightweight
  `DELETE`s of `=` literals (at most 128 KiB), the inserts then sent with `insert_deduplicate=0`;
  `ignore`; `plain` rows without the two columns; DDL acknowledged. A data error naming a row
  (`(at row N)`) fails that record for good, the rows before it written again alone; one naming no
  row fails the run's first record for good; any other error is retried by the pipeline. Parallel
  writes (I174). The source `clickhouse`: a table or a query read by keyset,
  `WHERE (cursor, key) > ({a0:T}, ...) ORDER BY cursor, key LIMIT page_rows` (10,000), the bounds
  query parameters of the columns' own types and `toString`'s text; then, with `cursor`, polling
  every `poll_interval` (5 s); `snapshot: "never"` starting past the greatest cursor; rows inserts,
  or deletes by `deleted_column`; a `DateTime` cursor the commit time; values by the column's type
  (`to_value`). The checkpoint fit's bytes (`{"after":[{"t":...,"v":...}]}`). In a job with
  `chunk_rows`, a `Chunker` (I174): `count()`, then each chunk's start by `LIMIT 1 OFFSET
  chunk_rows`, read by the key in pages. The params in akit-config (`sync/clickhouse.rs`,
  `Source::ClickHouse`, `SinkModule::ClickHouse`), no longer refused as not supported yet.
- **Done when**: fit's `sync/clickhouse` tests pass ported against a stand-in server (the token,
  literals and conditions, values by type, rows parsed, the params' refusals, inserts and their
  runs, flagged and lightweight deletes, build errors, versions, splits and bad rows, failover, the
  connection test, the source's pages, positions, polls, `snapshot: "never"`, chunks, errors), the
  TLS options against an akio TLS server, and fit's interop tests (`test/sync/clickhouse_test.go`)
  ported, `#[ignore]`d, for the server `AKIT_SYNC_CH_URL` names, passing against ClickHouse 25.8
  on the benchmark host on epoll and io_uring.
- **Touches**: `akit-sync-clickhouse` (new), `akit-config` (`sync/clickhouse.rs`, `sync.rs`),
  `akit` (`sync_registry`), `tests/compat`, `docs/reference`.
- **fit**: `sync/clickhouse` (`conn.go`, `sink.go`, `source.go`, `values.go` and their tests),
  `test/sync/clickhouse_test.go`, `test/sync/run.sh`; I170.
- **Status**: done (2026-11-30); see the progress log.

### I178 Sync IX: HTTP as a source and a sink

- **Do**: fit's I171 in a new crate, `akit-sync-http`, by I173's recipe. The source `http`: the
  bodies a route's handler `sync_ingest` offers it (`Intake::offer`, which never waits), read into
  records on the pipeline's source thread: without `codec`, a sequence of JSON values, each an
  object or an array of objects (so JSON and NDJSON alike), the `json` codec's `form` (`plain`
  rows or whole `record`s), a `Content-Type` of JSON, NDJSON, JSON lines, a `+json` type,
  `text/plain` or none, any other refused (415); with `codec`, any type, `framing` `lines` (each
  line, empty ones skipped, `\r` dropped) or `body`. A body is read whole before any record is
  emitted: one bad value answers 400 and writes nothing. A request is a transaction (`Tx.ID`
  `http-<run>-<n>` when it holds more than one record), its last record carrying the position
  `{"run":"<12 hex digits>","request":<n>}`, fit's bytes, so the watermark never stops inside a
  request; records get `source` `http`, `namespace` (`http`) and the request's time as their
  commit time when they have none. The request is answered 200 with its count once every sink
  has acknowledged its records, at the watermark (`Source::acknowledged`), what `on_error` took
  counting as acknowledged; 503 for what a run emitted and did not have acknowledged when it
  restarts, and for what waits when the source is dropped (fit's `Cleanup`) or its run stops.
  `max_pending_requests` (1,024, at most 1,000,000) counts a request from its offer until it is
  answered for good, `max_pending_bytes` (64 MiB) the bodies not yet read, one body always
  fitting when none waits; past either a body is refused at once (503). The source is found by its
  pipeline's name: a slot a pipeline name has, which the handler takes when its route is
  compiled and the source fills while its run runs, a second run of the name taking it over. The
  sink `http`: batches posted (`method` `POST` or `PUT`) as NDJSON (`application/x-ndjson`) or a
  JSON array (`format: "json"`), `form` `plain` or `record`, or a `codec`'s body sent with
  `content_type`; requests of at most `max_request_bytes` (8 MiB) in order, a record larger alone
  failing for good; `headers` (not `Authorization`, `Content-Type`, `Content-Length`, `Host` or
  the idempotency header), basic (`username`, `password_env`) or bearer (`bearer_token_env`)
  authentication from the environment; TLS with `ca_file`, `cert_file`, `key_file`,
  `server_name`; an idempotency key in `idempotency_header` (`Idempotency-Key`): 32 hex digits of
  a SHA-256 of each record's origin (or position), length first, and the body, fit's bytes, the
  same each time a request is sent again. A 2xx acknowledges the request's records; a 5xx, 408,
  429, a timeout or a connection's error is retried by the pipeline from the request that failed;
  any other answer (a 3xx among them: no redirects) fails them for good. Through akio's
  asynchronous client on the role's engine (or one of the sink's own), the writer's thread waiting
  with `timeout` (30 s), connecting by 10 s at most, answers read up to 1 MiB, their first 300
  bytes in errors; `test` sends `HEAD`. Parallel writes (I174). The handler `sync_ingest`:
  `pipeline`, `timeout` (30 s), `max_body_bytes` (8 MiB, at most 1 GiB), `retry_after` (1 s, in
  whole seconds, at least 1). On the I/O thread it reads the body as it comes (a streamed body,
  akio's `limit_body` past the limit) into a buffer bounded by `max_body_bytes` (413 past it, a
  declared length past it at once), offers it to the source, and detaches the request under a
  deadline (akio's `Detached::deadline`, ADR-195): answered by the source from the pipeline's
  thread, or 503 by akio-http's timer once `timeout` passes. Answers are JSON, `{"records":n}`
  with 200 and `{"records":0,"error":"..."}` otherwise, `Cache-Control: no-store`; 503 with
  `Retry-After` while the pipeline does not run or the source is full; 405 with `Allow: POST`.
  The params in akit-config (`sync/http.rs`: `Source::Http`, `SinkModule::Http`,
  `Handler::SyncIngest`), no longer refused as not supported yet; the handler in akit's
  `STANDARD` (and `akit build`'s), the connectors in `akit::sync_registry`.
- **Done when**: fit's `sync/httpsync` tests (`source_test.go`, `sink_test.go`, `edges_test.go`)
  and `handler/syncingest` tests pass ported: a request answered 200 only once the sink has its
  records, in JSON, NDJSON and arrays, with its transaction and position; bad bodies 400, other
  types 415; codecs by line and by body; form `record`; the pending requests and bytes bound;
  the pipeline's stop and a run again answering 503; a source taken over; a skipped record
  answered 200; the sink's retries after a 503 and a timeout carrying one key and one body; splits
  into JSON arrays with keys of their own and a failure naming its first record; permanent and
  transient answers; the key's bytes against fit's `IdempotencyKey`; basic authentication and a
  codec; the params' and files' refusals; a write stopped by its `Ctx`; TLS against an akio
  server asking for a client certificate; a job's parallel writers; `test`'s `HEAD`. Served in
  the test's process behind `basic_auth`: clients sending each record again until answered 200
  lose none across a restart of serving and sync; a full queue answers 503 with `Retry-After` at
  once while other routes are served; 401, 405, 413, 400, 415, 503 past the timeout and while no
  pipeline runs; a chunked body past the limit, a body cut off, and a pipeline stopping while a
  body arrives. fit has no interop tests for I171.
- **Touches**: `akit-sync-http` (new), `akit-config` (`sync/http.rs`, `sync.rs`, `model.rs`),
  `akit` (`sync_registry`, `STANDARD`, `build`'s `STANDARD`, the workers' cases),
  `tests/compat`, `docs/reference`, `docs/modules.md`.
- **fit**: `sync/httpsync` (`source.go`, `sink.go` and their tests), `handler/syncingest`
  (`syncingest.go` and its tests); I171.
- **Status**: done (2026-11-30); see the progress log.

### I194 Sync: S3 and compatibles as a source and a sink

- **Do**: fit's I187 in a new crate, `akit-sync-s3`, over akio's asynchronous HTTP client as
  I177's (`conn.rs`'s pattern copied: the role's engine, or one of the connection's own made at
  the first request; the writer's or reader's thread waiting for the answer, giving up once its
  `Ctx` is done; every request bounded by `timeout`, 60 s, connecting by 10 s at most, an answer by
  80 MiB, no redirects; a body past 1 MiB written to the connection in pieces of 256 KiB as it
  drains, below 1 MiB queued). AWS Signature Version 4 is akit's own (`Signer`, fit's decision:
  nothing in fit or fib spoke S3), on akio-crypto's SHA-256 and HMAC: the whole body's SHA-256
  signed (no `UNSIGNED-PAYLOAD`), `host`, `content-type`, `content-md5` and `x-amz-*` signed, the
  day's signing key kept. `Conn`: `endpoint` (AWS's of `region` when left out), `addressing`
  `virtual` for AWS and `path` for an endpoint (a dotted bucket refused with `virtual` over
  HTTPS), `access_key_id` with its secret from `secret_access_key_env` and a
  `session_token_env`, read once when the module loads (no AWS credential chain), unsigned
  requests without them, TLS with `ca_file` and `server_name`; S3's errors read from their XML
  (`Code`, `Message`) by a small XML reader of the crate's own. The sink `s3`: each batch put as
  objects of lines by a codec (`line`, `json`, `csv`, a plugin's; `{ext}` `.txt`, `.jsonl`, `.csv`
  and `.gz` with `gzip`, `Content-Type` to match), a new object past `max_object_bytes` (64 MiB,
  at most 5 GiB) and at each change of namespace when the key names it, each put whole; nothing
  kept across batches, so objects roll by the sink's `batch` limits. An object is named by `key`
  (`{namespace}/{date}/{timestamp}-{position}{ext}`) from its first record: its commit time in UTC
  (the clock's when it has none) and `{position}`, 20 hex digits of a SHA-256 of its namespace and
  origin, or position, or the nearest position and how far, or its lines, fit's bytes; so a batch
  written again is the same object with the same bytes. A failure past the first object is the
  batch's from that object's first record; a record the codec fails on, or a key past 1024 bytes,
  fails for good. Parallel writes (I174). The source `s3`: `ListObjectsV2` under `prefix` from the
  last key (`start_after` first), pages of 1,000, keys ending in `/` skipped, a server that
  ignores `start-after` handled; each object read in ranges of `range_bytes` (8 MiB, at most 64
  MiB) with `If-Match` on its `ETag` (changed: the run fails; gone: skipped with a warning; 416:
  its end; a server answering 200 whole: read from the offset), gunzipped by `decompress` (`auto`
  by `.gz`, gzip members one after the other as Go reads them), lines as the `file` source's
  (`\r` dropped, a last line without a newline, `max_line_bytes` cut and counted, a line the
  codec fails on a message record of the line and the error); records namespaced by the key (or
  `namespace`), keyed `{object, offset}` (and `n`), the commit time the object's last
  modification; each line's last record the position `{"key":...,"offset":...}` past it and the
  object's last `"end":true`, fit's bytes, so a restart resumes inside an object (a gzipped one
  read again from its start, its bytes up to the offset skipped); a stream listing again every
  `poll_interval` (30 s, on a `Clock`). The params in akit-config (`sync/s3.rs`, `Source::S3`,
  `SinkModule::S3`), no longer refused as not supported yet.
- **Done when**: fit's `sync/s3` tests pass ported against a stand-in bucket that checks every
  request's signature (SigV4 against AWS's four published examples, escaping, the params'
  refusals, URLs, a batch written twice, a partial write, namespaces and tokens, keys and CSV, the
  clock, errors, resumes inside plain and gzipped objects, polls, objects changing, listings,
  gzip, records, the connection test, a round trip), TLS and a session token against an akio TLS
  server, and fit's interop tests (`test/sync/s3_test.go`) ported, `#[ignore]`d, for the servers
  `AKIT_SYNC_MINIO_URL` and `AKIT_SYNC_SEAWEED_URL` name, passing against MinIO and SeaweedFS on
  the benchmark host on epoll and io_uring.
- **Touches**: `akit-sync-s3` (new), `akit-config` (`sync/s3.rs`, `sync.rs`), `akit`
  (`sync_registry`), `tests/compat`, `docs/reference`.
- **fit**: `sync/s3` (`sigv4.go`, `client.go`, `sink.go`, `source.go` and their tests),
  `test/sync/s3_test.go`, `test/sync/run.sh`; I187.
- **Status**: done (2026-11-30); see the progress log.

### The database wires' network (I188 to I190b, I206 to I208)

MongoDB's and SQL Server's sources and sinks reach their servers through `akit-sync-net`, as the
message systems' do (below): a connection dialled by the role's akio engine, read and written by
the connector's thread within deadlines, its `Ctx` interrupting a wait. TLS runs on that thread
too, on akio's `BlockingTls` over the connection (akit's A328, akio's ADR-201): MongoDB's from
the start, SQL Server's inside its pre-login packets (TDS 7.4) or first (TDS 8). Each wire is
written in Rust in its crate, from fit's (no drivers, no async runtime, rule 16); interop runs on
the benchmark host in Docker, unit tests against in-process fakes of each server, as fit's do.

### I188 Sync: a MongoDB client, BSON and OP_MSG

- **Do**: fit's I181 in `akit-sync-mongo`'s `wire`: BSON to and from the record's values (types
  with no match tagged as canonical extended JSON, a map of that shape written back as its type;
  integers int64, decimals exact as decimal128 or refused, times UTC milliseconds), `OP_MSG` with
  sections and checksums read, `hello` over `OP_MSG` and the primary found as fit finds it (the
  seeds, then the members a server names, rounds of 100 ms to 1 s for the selection timeout; no
  monitoring thread: looked for again on a connection's error or a not-primary answer), a command
  sent at most twice, a bounded pool of connections to the primary (`max_conns`, 4) with cursors
  holding theirs, `getMore`, SCRAM-SHA-256 without SASLprep (the salted password kept per client),
  TLS, servers before 4.2 refused, timeouts on every round trip and an answer's size checked before
  it is read, `mongodb://` connection strings with fit's options (others refused).
- **Done when**: fit's `sync/mongo/wire` tests pass ported, against an in-process fake server (a
  BSON fuzz target too); interop with replica sets of MongoDB 6, 7 and 8 in Docker on the
  benchmark host, over TLS with SCRAM, a stepped-down primary followed.
- **Touches**: `akit-sync-mongo` (new).
- **fit**: `sync/mongo/wire`; I181.
- **Status**: done (2026-11-30); see the progress log.

### I189 Sync: MongoDB as a source

- **Do**: fit's I182: the source `mongo`, change streams of a collection, a database (a `$match`
  on `ns.coll`) or the deployment with `fullDocument` `updateLookup` or `whenAvailable`; the key
  `{"_id": ...}`; positions in the record's canonical JSON (`{"token": ...}`, and during the
  snapshot the stream's start token, the namespace and the last `_id`); a snapshot by `_id` with
  `find`'s `min` and `max` on the `_id` index, read concern `majority`, after the stream's start
  token is taken; transactions from `lsid` and `txnNumber`; `drop`, `rename` and `dropDatabase` as
  `ddl` records; cursors resumed in place up to five times; a token the oplog lost or an invalidate
  an error asking for a new snapshot; a job's chunks from `count` and a sorted `$sample`
  (`chunk_documents`, 100,000).
- **Done when**: fit's `sync/mongo` source tests pass ported against the fake; interop: a snapshot
  then every kind of change and a transaction over TLS, a restart from a position, a drop and an
  invalidate, a stepped-down primary, a copy across random kills converging, a job's chunks.
- **Touches**: `akit-sync-mongo`, `akit-config` (`sync/mongo.rs`), `akit`, `tests/compat`,
  `docs/reference`.
- **fit**: `sync/mongo/source.go`; I182.
- **Status**: done (2026-11-30); see the progress log.

### I190, I190b Sync: MongoDB as a sink; one set of MongoDB connection params

- **Do**: fit's I183 and I183b: the sink `mongo`, `update` with replace-upserts by `_id` and
  `delete` with `limit: 1`, unordered, only each document's last record of a batch sent, a failed
  document's run written again in order so the error names the exact record; a document's write
  errors permanent unless their code may pass; write concern (`w`, `journal`, `write_timeout`;
  `w: 0` refused); the namespace's database and collection, `database` and `collection` over
  them; a parallel sink on the client's pool. One set of connection params for the source and the
  sink from the start (fit's I183b: `uri` or `hosts`, `replica_set`, `username`, `password_env`,
  `auth_source`, `tls`, `ca_file`, `cert_file`, `key_file`, `server_name`, `connect_timeout`,
  `timeout`, `max_conns`; no password in `uri`).
- **Done when**: fit's sink tests pass ported; interop: changes written in random batches and again
  from earlier records ending as the changes leave them, `generate`'s records through a pipeline
  killed at random points equal to a run without kills, a collection of every BSON type copied
  byte for byte, a validator's refusal permanent, the connection test; MongoDB-to-MongoDB.
- **Touches**: `akit-sync-mongo`, `akit-config` (`sync/mongo.rs`), `tests/compat`,
  `docs/reference`.
- **fit**: `sync/mongo/sink.go`, `sync/mongo/conn.go`; I183, I183b.
- **Status**: done (2026-11-30); see the progress log.

### The database wires (I179 to I187)

MySQL's and PostgreSQL's clients are written in Rust in their crates (`akit-sync-mysql`,
`akit-sync-postgres`), as fit writes its own (`sync/mysql/wire`, `sync/postgres/wire`), over
`akit-sync-net`'s `Io`: a connection dialled by the role's akio engine, read and written by the
pipeline's thread as a blocking stream within a timeout, the I/O thread only filling its bounded
inbox. fit's decision that a database's connection is a blocking one on a goroutine of its own
holds as such: the pipeline's thread is that goroutine. TLS, which both begin after a clear
exchange, is akio's `BlockingTls` over the stream (A328, akio's ADR-201, on akio's main since
`1174dbf2`). MySQL's `caching_sha2_password` full
authentication without TLS needs RSA-OAEP (A329): until then it works over TLS or with a password
the server has cached, and fails otherwise naming A329. Interop runs on the benchmark host in
Docker (fit's `test/sync/mysql.sh` and `postgres.sh` images and settings), in a directory of its
own, under the host's lock rules; unit tests run against in-process fakes of the servers, as
fit's do. fit's decisions pending review in each section bind as they stand.

### I179 Sync VI b: a MySQL client: connections, authentication and queries

- **Do**: fit's I172 in `akit-sync-mysql`'s `wire`: the handshake; `mysql_native_password`,
  `caching_sha2_password` (the fast path, and the full authentication over TLS or with the
  server's RSA key, A329), `sha256_password`, `mysql_clear_password` over TLS only; an auth
  switch; text queries and result sets; prepared statements with the binary protocol;
  multi-row inserts with parameters within 65,535 placeholders and `max_allowed_packet`;
  transactions; every wait bounded by the config's timeout; values typed by their column as
  fit's (decision 6), parameters as fit's (decision 7); one call at a time; a packet at most
  64 MiB, 4,096 columns; compression, `LOAD DATA LOCAL`, multi-statements and long data left out.
  TLS on akio's `BlockingTls` (A328).
- **Done when**: fit's `sync/mysql/wire` tests pass ported against an in-process fake server; in
  Docker on the benchmark host with MySQL 5.7, 8.0, 8.4 and MariaDB 10.11 and 11: every column
  type through a prepared statement, each plugin authenticates, a server closing mid-result is an
  error, not a hang.
- **Touches**: `akit-sync-mysql` (new), `akit-sync-net`.
- **fit**: `sync/mysql/wire`; I172.
- **Status**: done (2026-11-30); see the progress log. MySQL 5.7's official image offers TLS
  only with RSA and DHE key exchange, which akio's TLS does not have: akit reaches 5.7 in the
  clear.

### I180 Sync VI c: the MySQL binlog: events and values

- **Do**: fit's I173 in `akit-sync-mysql`'s `binlog`: a decoder of whole events keeping the format
  description and table maps (format description, rotate, MySQL's and MariaDB's GTIDs with 8.3's
  tagged ones, query, table map with its optional metadata, rows events v1 and v2, partial JSON
  updates applied, XID, heartbeat v1 and v2, MariaDB's compressed events and MySQL's
  `Transaction_payload` on akio's zstd and deflate), CRC32 checked; every column type to
  akit-sync's values as fit's decision 2; a reader of binlog files; fit's bounds (an event 64 MiB,
  a rows event's values 64 MiB, 4,096 columns and table maps, JSON 100 deep).
- **Done when**: fit's captured binlogs (`testdata/*.binlog`, every server version) decode to the
  workload's rows; a fuzz target over the reader neither panics nor allocates past its bounds;
  each captured event with a byte changed or cut decodes or fails cleanly.
- **Touches**: `akit-sync-mysql`.
- **fit**: `sync/mysql/binlog`; I173.
- **Status**: done (2026-11-30); see the progress log. The interop that captured fit's testdata
  is fit's; akit decodes the same captures.

### I181 Sync VI d: MySQL and MariaDB as a source

- **Do**: fit's I174: the source `mysql` (`server_id`, `tables` and `exclude` globs, `keys`,
  `heartbeat`, the sink's connection params): connects as a replica, checks `log_bin`,
  `binlog_format = ROW` and `binlog_row_image = FULL`, starts from the checkpoint's GTID set or
  file and offset (MySQL's `COM_BINLOG_DUMP_GTID`, MariaDB's `slave_connect_state`), else from
  now; column names from the table map or `information_schema`, read again after a DDL; an update
  that changes its key as a delete and an insert; a transaction's records flagged and the last
  carrying the position; DDL as `ddl` records; a cut stream read again where it was; lag in bytes.
- **Done when**: fit's `sync/mysql` source tests pass ported against the fake server; in Docker:
  inserts, updates and deletes across tables, a DDL mid-stream, a server restart and a binlog
  purge (an error asking for a new snapshot); akit killed at random points loses no transaction.
- **Touches**: `akit-sync-mysql`, `akit-config` (`sync/mysql.rs`), `akit`, `tests/compat`,
  `docs/reference`.
- **fit**: `sync/mysql/source*.go`; I174.
- **Status**: done (2026-11-30); see the progress log. `snapshot` takes `never` alone until I182.

### I182 Sync VI e: the MySQL snapshot and its hand-over to the binlog

- **Do**: fit's I175: `snapshot` `initial`, `always` or `never`: the binlog position read first,
  then each table read in chunks by primary key in a `REPEATABLE READ` transaction with a
  consistent snapshot, without global locks; the stream then starts from the position read
  first; progress in the checkpoint; a table without a key refused unless `keys` names one; the
  snapshot as a `Chunker` for `mode: "once"` jobs (I174).
- **Done when**: fit's snapshot tests pass ported; in Docker a snapshot of tables written to
  during it ends with the sink equal to the source by checksum, and one interrupted resumes at its
  next chunk.
- **Touches**: `akit-sync-mysql`.
- **fit**: `sync/mysql/source_snapshot.go`; I175.
- **Status**: done (2026-11-30); see the progress log. The check by a checksum through the sink
  comes with I183's sink; until then the interop compares the copy row by row.

### I183 Sync VI f: MySQL and TiDB as a sink

- **Do**: fit's I176: the sink `mysql`: inserts and updates as `INSERT ... ON DUPLICATE KEY
  UPDATE`, deletes by key, batched per table in multi-row statements; `transactions` `source` or
  `batch`; `ddl` `report` or `stop`; TiDB's differences (a transaction's size, `AUTO_RANDOM`)
  handled or refused, as fit's `sync/tidb` does; parallel writes for jobs.
- **Done when**: fit's sink tests pass ported; in Docker a MySQL-to-MySQL pipeline under a mixed
  load ends equal by checksum, across replays and a kill, and against TiDB.
- **Touches**: `akit-sync-mysql`, `akit-config`, `tests/compat`, `docs/reference`.
- **fit**: `sync/mysql/sink.go`, `sync/tidb`; I176.
- **Status**: done (2026-11-30); see the progress log. fit's `sync/tidb` is a TiDB source, which
  comes with TiCDC in I192; `checkpoint: sink` in force since I198.

### I184 Sync VI g: a PostgreSQL client

- **Do**: fit's I177 in `akit-sync-postgres`'s `wire`: startup; TLS (`sslmode`, `verify-full`
  the default where TLS is used; akio's `BlockingTls`, A328); SCRAM-SHA-256 with and without channel binding,
  MD5 refused unless enabled; the simple and extended query protocols; `COPY FROM STDIN`; the
  replication connection's commands; PostgreSQL 13 to 17.
- **Done when**: fit's `sync/postgres/wire` tests pass ported against a fake server; in Docker
  with each version: every common type through the extended protocol, `COPY` of a million rows,
  SCRAM with and without channel binding.
- **Touches**: `akit-sync-postgres` (new), `akit-sync-net`.
- **fit**: `sync/postgres/wire`; I177.
- **Status**: done (2026-11-30); see the progress log.

### I185 Sync VI h: PostgreSQL as a source

- **Do**: fit's I178: the source `postgres`: the publication and the slot created when missing
  (`create`) or required; `START_REPLICATION` with `pgoutput` (protocol 2, streamed large
  transactions where the server has them); relation, insert, update, delete, truncate, begin and
  commit messages to records typed by their type OIDs; `REPLICA IDENTITY` checked; standby status
  with the flushed LSN only once the sinks have it; keepalives answered; slot lag with a warning.
- **Done when**: fit's source tests pass ported; in Docker with each version: changes across
  tables, a large transaction, a truncate, a server restart; `confirmed_flush_lsn` never past what
  the sinks have; a kill loses no transaction.
- **Touches**: `akit-sync-postgres`, `akit-config` (`sync/postgres.rs`), `akit`, `tests/compat`,
  `docs/reference`.
- **fit**: `sync/postgres/source*.go`; I178.
- **Status**: done (2026-11-30); see the progress log. `snapshot` took `never` alone until I186.

### I186 Sync VI i: the PostgreSQL snapshot

- **Do**: fit's I179: the slot created with `EXPORT_SNAPSHOT`, the tables read in chunks by key in
  transactions that `SET TRANSACTION SNAPSHOT` to it, in parallel; the stream starts at the slot's
  consistent point; progress in the checkpoint; a `Chunker` for jobs.
- **Done when**: fit's snapshot tests pass ported; in Docker a snapshot under writes ends equal by
  checksum; a resumed snapshot whose exported snapshot is gone starts its table again and says so.
- **Touches**: `akit-sync-postgres`.
- **fit**: `sync/postgres/source_snapshot.go`; I179.
- **Status**: done (2026-11-30); see the progress log.

### I187 Sync VI j: PostgreSQL as a sink

- **Do**: fit's I180: the sink `postgres`: `INSERT ... ON CONFLICT (key) DO UPDATE` and deletes by
  key, batched per table; `COPY` into a temporary table and a merge for snapshots; the source's
  transactions kept when asked; types mapped from the record's values, the mapping documented.
- **Done when**: fit's `sync/postgres/sink` tests pass ported; in Docker PostgreSQL-to-PostgreSQL
  and MySQL-to-PostgreSQL pipelines end equal by checksum under a mixed load, across replays and a
  kill.
- **Touches**: `akit-sync-postgres`, `akit-config`, `tests/compat`, `docs/reference`.
- **fit**: `sync/postgres/sink`; I180.
- **Status**: done (2026-11-30); see the progress log. `checkpoint: sink` in force since I198.

### The message systems' network (I191 to I205)

The message systems' sources and sinks reach their servers through one client layer of akit's,
`akit-sync-net`, written for them first and shared by their crates: a TCP or TLS connection
dialled by the role's akio engine (`Registry::engine`; an engine of the crate's own in tests),
with happy eyeballs and a connect timeout; its I/O thread only appends what arrives to the
connection's inbox, bounded, and holds the connection's reads past a mark until the connector's
thread has taken what is there (rule 8); the connector's thread (a pipeline's, never an I/O
thread) writes requests and parses replies from the inbox within a deadline, and a `Ctx` that ends
interrupts the wait. akit-tls's Redis client (I62) works this way; this is it, made general. Each
protocol's wire is written in Rust in its crate, as fit writes its own (no drivers, no async
runtime, rule 16). Interop runs on the benchmark host in Docker, in a directory of its own, under
the host's lock rules; unit tests run against in-process fakes of each server, as fit's do.

`akit-sync-net` is on main since 2026-11-30, built first by the database wires' session (I179):
the databases' connectors (MySQL, PostgreSQL, MongoDB, SQL Server) share it too, and take a
stream as `std::io::Read` and `Write` (`Stream::into_io`) where their protocol reads its own
framing or begins TLS after a clear exchange (akio's `BlockingTls`, A328).

### I191 Sync VI: a Kafka client

- **Do**: fit's I184 in `akit-sync-kafka`'s `wire`: the non-flexible API versions fit speaks
  (Produce 3–8, Fetch 4–11, ListOffsets 1–5, Metadata 1–8, CreateTopics 2–4, DeleteTopics 1–3,
  SaslHandshake 1, SaslAuthenticate 1, ApiVersions 0), the highest both sides speak picked at
  connect; record batches v2 with gzip, snappy, lz4 and zstd (akio's codecs where akio has them,
  an akio API request where it does not); SASL PLAIN and SCRAM-SHA-256/512, TLS; leaders followed
  by retrying with fit's backoff; the Java client's murmur2 partitioner; one connection per broker
  for produce, metadata and offsets and one for fetches; responses bounded (`max_response_bytes`),
  decompression bounded before it allocates. Not a consumer group: offsets are the checkpoint's.
- **Done when**: fit's `sync/kafka/wire` tests pass ported, against an in-process fake cluster;
  interop with Kafka 3.9 (three KRaft brokers) and Redpanda in Docker on the benchmark host: every
  compression both ways, SASL and TLS, a leader stopped mid-fetch and mid-produce losing nothing.
- **Touches**: `akit-sync-kafka` (new), `akit-sync-net` (new).
- **fit**: `sync/kafka/wire`; I184.
- **Status**: done (2026-11-30).

### I192 Sync VII: Kafka as a source and a sink

- **Do**: fit's I185: the source `kafka` (topics and partitions from the checkpoint's offsets,
  `{"offsets": {topic: {partition: next}}}` on the last record of each message, a message's records
  a transaction; `start`, `offset_reset`, committed messages only by default, partitions added found
  each minute; a job stops at each partition's end as it was when it started), the sink `kafka` (the
  record's key as the message key, murmur2's partition, keyless records of a batch to one partition,
  batches of `max_batch_bytes`, `acks: "all"`, `compression: "lz4"`, tombstones for keyed deletes,
  `MESSAGE_TOO_LARGE` split then failed for good), and the codec `raw`. The other codecs and the
  source `tidb` are I192b's.
- **Done when**: fit's `sync/kafka` tests pass ported, against the fake cluster; interop on the
  benchmark host: a Kafka-to-Kafka copy of keyed messages across kills keeps each key's order and
  loses nothing, on Kafka and Redpanda.
- **Touches**: `akit-sync-kafka`, `akit-config` (`sync/kafka.rs`), `akit`, `tests/compat`,
  `docs/reference`.
- **fit**: `sync/kafka`; I185.
- **Status**: done (2026-11-30).

### I192b Sync VII b: Kafka's change-event codecs; TiDB through TiCDC

- **Do**: the rest of fit's I185: the codecs `canal_json`, `debezium` and `ticdc_simple`, fit's
  byte for byte, under any source and sink that takes a codec; the source `tidb` (TiCDC's
  changefeed to Kafka, and the snapshot over the MySQL protocol at a TS) once the MySQL client
  (I179) is on main.
- **Done when**: fit's codec tests and TiCDC testdata decode as fit's do; interop on the benchmark
  host: records through the kafka sink and back through the kafka source in each codec; a TiDB
  changefeed followed after its snapshot.
- **Touches**: `akit-sync` (codecs), `akit-sync-kafka`, `akit-config`, `tests/compat`,
  `docs/reference`.
- **fit**: `sync/kafka` (codecs), `sync/tidb`; I185.
- **Status**: done (2026-11-30); see the progress log.

### I193 Sync VIII: Redis as a source and a sink

- **Do**: fit's I186: a RESP2 and RESP3 client in `akit-sync-redis` (`HELLO 3 AUTH ... SETNAME`,
  falling back to RESP2 and `AUTH`, `SELECT`, TLS, pipelining, every RESP3 type, attributes
  skipped, pushes dropped, replies bounded: a string 64 MiB, 1<<20 elements and 256 MiB a reply,
  8 deep), one connection for the source and one for the sink, dialled at first use and again after
  it breaks. The source `redis` reads streams with `XREAD` after the checkpoint's IDs
  (`{"streams": {...}}` on every record), `snapshot` `initial` or `never`, `form` `fields` or
  `record`; the sink `redis` writes `XADD` to a stream from the namespace (`entry_id` `auto` or
  `key`, an ID at or below the stream's top counted as written) or one key per record (`SET` of
  `json` or `record`, `hash` as `MULTI`/`DEL`/`HSET`/`PEXPIRE`/`EXEC`, `DEL` on a delete, `ttl`),
  pipelined up to `max_pipeline`; fit's list of retried server errors; fit's defaults.
- **Done when**: fit's `sync/redis` and `sync/redis/wire` tests pass ported, against an
  in-process fake; interop with Redis 7 and Valkey 8 in Docker on the benchmark host: a stream
  copied across kills holds every entry once with `entry_id: "key"`.
- **Touches**: `akit-sync-redis` (new), `akit-sync-net`, `akit-config` (`sync/redis.rs`), `akit`,
  `tests/compat`, `docs/reference`.
- **fit**: `sync/redis`; I186.
- **Status**: done (2026-11-30); see the progress log.

### I196 Sync XI: metrics, logs and dead letters

- **Do**: fit's I189 in `akit-sync`: the sink `dead_letters` (a pipeline's dead letters kept in a
  bounded JSONL file of `state_dir`, byte for byte fit's, `max_records`, `max_bytes`,
  `when_full`), listed, dropped and replayed through `Runtime` (`dead_letters`,
  `drop_dead_letters`, `replay_dead_letters`); metrics per pipeline and sink (records and bytes in
  and out, batches, retries, errors, dead letters, the queue, lag) as `akit_sync_*` through the
  role's `metrics`; the status's `sinks` and `dead_letters`; error logs at most one each 10 s per
  pipeline. The Admin API's dead-letters routes and `akit sync dead-letters`, on I195's.
- **Done when**: fit's `metrics_test.go` and `deadletters_test.go` pass ported: each metric checked,
  a dead letter replayed after its cause is fixed reaches the sink once.
- **Touches**: `akit-sync`, `akit-config`, `tests/compat`, `docs/reference`.
- **fit**: `sync/metrics.go`, `sync/deadletters.go`; I189.
- **Status**: done (2026-12-01); see the progress log. In two parts (decision 313): the sink
  `dead_letters` first, then the meters, metrics, logs, replay, routes and `akit sync
  dead-letters` on I195's meter and restart.

### I198 Sync XIII: exactly once into transactional sinks

- **Do**: fit's I191 in `akit-sync`: a sink may keep the pipeline's checkpoint itself, written in
  the transaction of the records it covers (`Sink::keeps_checkpoint`, `Sink::read_checkpoint`,
  fit's `CheckpointSink`); each run asks the sinks first and starts from their position when every
  sink keeps the same one, of the file's lineage; the checkpoint file's `lineage` (minted for every
  stream at its first start and for each new job from the source's start) and `wrote` (the last
  position the sinks were handed before position-only records); `Record::lineage`, which the
  http sink's idempotency key and doris' label add, as fit's. The MySQL, PostgreSQL and SQL Server
  sinks' `checkpoint: sink`, whose tables they already make and write, brought into force.
- **Done when**: fit's `sinkcheckpoint_test.go` passes ported (a sink of the tests' that keeps its
  checkpoint, killed at every point, ends with every record once; the sink ahead of the file is
  taken, a lost file takes the sinks', a sink keeping none or another position leaves the file
  serving, a failed read retries, a job in chunks keeps its file, a stop ends a read); fit's
  `exactly_once_test.go` against MySQL, PostgreSQL and SQL Server in Docker on the benchmark
  host: a trigger counting every write sees as many writes as rows across kills with
  `checkpoint: sink`.
- **Touches**: `akit-sync`, `akit-sync-mysql`, `akit-sync-postgres`, `akit-sync-mssql`,
  `akit-sync-http`, `akit-sync-doris`, `docs/reference`.
- **fit**: `sync/sinkcheckpoint.go`, `sync/checkpoint.go`, `test/sync/exactly_once_test.go`; I191.
- **Status**: the core and the sinks done (2026-12-01); see the progress log. fit's reset and
  position set by hand, which start a lineage, come with the Admin API (I195).
### I199 Sync XIV: the interoperability and recovery matrix

- **Do**: fit's I192 matrix, with I222's second round, for every source akit has: each source against one fixed set of sinks
  (PostgreSQL, MySQL, MongoDB, Elasticsearch, ClickHouse, Redis), a pipeline into all of them at
  once killed at random crash points under a mixed load, every sink then equal to the source row
  for row (fit's `mxModel`). The sources: PostgreSQL, MySQL, MongoDB, TiDB through TiCDC, Debezium's
  events in Kafka, RabbitMQ, NATS JetStream, Pulsar, MQTT (Mosquitto and EMQX), SQL Server's CDC
  and Doris; Pulsar and MQTT, landed meanwhile, are in it (decision 343), so I213 keeps the second
  round's docs.
- **Done when**: the matrix passes on the benchmark host on epoll and io_uring, every cell; its
  configs are checked without servers in every test run.
- **Touches**: `tests/sync-matrix`, `tests/sync/matrix.sh`, `tests/sync/mysql.sh`,
  `tests/sync/nats.sh`.
- **fit**: `test/sync/matrix_test.go`, `test/sync/matrix2_test.go`, `test/sync/run.sh`; I192,
  I222.
- **Status**: done (2026-12-01; decisions 340-343); see the progress log and the
  [matrix](../tests/sync-matrix/README.md#the-matrix).

### I200 Sync XV: the benchmarks' harness

- **Do**: fit's I193 harness with akit among the movers, as the HTTP harness joins fit's: fit's
  `bench/sync` at `bench/FIT_REV` overlaid with akit's movers and configs (`bench/sync`: the
  scenarios, fit's configs read by akit, fit's results and scored report), staged and started on
  the benchmark host by `bench/sync/run.sh`; two akit builds in one run (`-base`) for same-run
  comparisons. The runs are the maintainer's benchmark tasks (rule 30).
- **Done when**: the harness stages and builds on the host (`-dry`), fit's `run.sh` overlaid with
  akit parses and keeps fit's scenarios, akit's configs validate; the plan's run and its report
  are a benchmark task's.
- **Touches**: `bench/sync`, `bench/README.md`, `crates/akit/tests/bench_sync.rs`.
- **fit**: `bench/sync`, `bench/cmd/benchreport`; I193.
- **Status**: the harness done (2026-12-01; decisions 318-322); see the progress log. Its runs,
  fit's plan and the per-sink counters' cost of I196, are rows of the
  [benchmark status](#benchmark-and-optimization-status). Landed ahead of I199 (its matrix).

### I201 Sync XVI: Sync's documentation and examples

- **Do**: fit's I194: a guide to Sync, `docs/guides/sync.md` and its Chinese twin: concepts, every
  connector with a config that loads, what each source needs on its server, types between systems,
  transforms, codecs and plugins, batch jobs (chunking sources, parallel writers), the checkpoint
  modes and `checkpoint sink`, dead letters, the Admin API, `akit sync` and the console, metrics,
  operations; fit's four examples.
- **Done when**: every config in the guide validates (`tests/docs_examples.rs`), the twins show the
  same configs, links checked.
- **Touches**: `docs/guides`, `docs/reference` (the `sync` intro), `crates/akit/tests/docs_examples.rs`.
- **fit**: `docs/sync.md`; I194.
- **Status**: done (2026-12-01; decisions 340-343); see the progress log.

### I195, I195b Sync IX b: the Admin API and `akit sync`; connection tests

- **Do**: fit's I188 and I188b: `/sync/pipelines` in the Admin API (and through the console): each
  pipeline's state, position, lag, throughput, queue, errors and last error; pause, resume, a new
  snapshot; the checkpoint shown, set and reset (a change that would skip or replay records needs
  `confirm`); a test of a source's or sink's connection; a dry run that reads the first records
  through the transforms, writing nothing and saving no position; `POST /sync/test` and
  `/sync/dry-run` for a pipeline's config not applied. `akit sync status|pause|resume|snapshot|
  checkpoint|test|dry-run` on top. The connectors' connection tests, each a cheap check that writes
  no record, for every connector that has one in fit (I195b).
- **Done when**: fit's `sync/control_test.go` passes ported; every endpoint is driven through
  `akit run` and `akit sync`; a dry run leaves the checkpoint and the sinks as they were; pause
  holds the source and keeps the checkpoint; the file connectors' tests pass and fail in unit tests.
- **Touches**: `akit-sync` (`runtime/control.rs`, `admin.rs`, the `connection_test` of `Source` and
  `Sink`), every connector crate, `akit-admin` (`/node`'s capability `sync`), `akit`
  (`sync_admin.rs`), `docs/guides/admin-api.md`.
- **fit**: `sync/control.go`, `admin/sync.go`, `cli/syncadmin.go`, the connectors' `Test`; I188,
  I188b.
- **Status**: done (2026-12-01); see the progress log.

### I197 Sync IX c: the console's Sync pages

- **Do**: fit's I190: the console's **Sync** menu (pipelines with state, lag and throughput
  sparklines; a pipeline's overview, editor from the schema, Test connection, Dry run, checkpoint
  and dead letters, each change that skips or replays records behind a confirmation), on I195's
  Admin API; the assistant's four read tools `sync_pipelines`, `sync_test`, `sync_dry_run` and
  `sync_dead_letters`, records' values shown as kinds unless `admin.assistant.data.send_records`;
  the skill `sync-pipeline`.
- **Done when**: fit's `sync_test.go` (the assistant's) and `TestSyncWords` (the pages') pass
  ported; the pages call the endpoints I195 serves.
- **Touches**: `akit-assistant` (`sync.rs`), `akit-admin` (`tests/sync_pages.rs`),
  `docs/guides/console.md`.
- **fit**: `app/workbench/web/sync`, `assistant/tools_sync.go`, `assistant/skills/sync-pipeline.md`;
  I190.
- **Status**: done (2026-12-01); see the progress log. The pages and the skill came with the
  console (I91, renamed by decision 037); their dead letters answer since I196.

### I202 Sync XVII: RabbitMQ as a source and a sink

- **Do**: fit's I211: an AMQP 0-9-1 client in `akit-sync-rabbitmq` (negotiation, PLAIN and
  EXTERNAL, TLS, heartbeats, `connection.blocked`, `channel.flow`, `basic.qos`, consume, ack and
  nack, publisher confirms, `basic.return`, frames bounded by `frame_max` and bodies by
  `max_message_bytes`); the source `rabbitmq` (queues consumed with a prefetch, each delivery
  acknowledged once every sink has it, the broker's position, a stream queue's offset in the
  checkpoint), the sink `rabbitmq` (publish to an exchange with a routing key template,
  persistent, a batch confirmed before it is acknowledged, a message ID from the record's
  position).
- **Done when**: fit's `sync/rabbitmq` tests pass ported against an in-process broker; interop with
  RabbitMQ 3.13 and 4.1 in Docker on the benchmark host: a quorum queue drained across kills loses
  nothing, a stream queue resumes from its offset, confirms hold a batch over TLS.
- **Touches**: `akit-sync-rabbitmq` (new), `akit-config` (`sync/rabbitmq.rs`), `akit`,
  `tests/compat`, `docs/reference`.
- **fit**: `sync/rabbitmq`; I211.
- **Status**: done (2026-11-30).

### I203 Sync XVIII: NATS JetStream as a source and a sink

- **Do**: fit's I212: a NATS client in `akit-sync-nats` (the text protocol, TLS, token, user and
  password, NKey and JWT credentials signed with Ed25519, reconnects across the servers and INFO's
  `connect_urls`, lame duck mode, keep-alive; JetStream's API over its subjects); the source `nats`
  (a durable pull consumer, created when asked, messages acknowledged once the sinks have them, the
  stream sequence in the record and the checkpoint; core subjects at most once); the sink `nats`
  (JetStream publish with `Nats-Msg-Id` from the record's position; core publish as an option).
- **Done when**: fit's `sync/nats` tests pass ported against an in-process server; interop with
  nats-server 2.10 and 2.11, three JetStream nodes, on the benchmark host: a stream copied across
  kills and a node's restart ends equal; a batch sent twice is stored once.
- **Touches**: `akit-sync-nats` (new), `akit-config` (`sync/nats.rs`), `akit`, `tests/compat`,
  `docs/reference`.
- **fit**: `sync/nats`; I212.
- **Status**: done (2026-11-30); see the progress log.

### I204 Sync XIX: Apache Pulsar as a source and a sink

- **Do**: fit's I213: Pulsar's binary protocol in `akit-sync-pulsar` (its protobuf commands encoded
  by hand; lookup with redirects and the proxy, partitioned metadata, producers, readers and
  subscriptions, flow permits, batches, LZ4, zlib, zstd and snappy, TLS and tokens, keep-alive);
  the source `pulsar` (a reader per partition from the checkpoint's message IDs, or a durable
  subscription acknowledged cumulatively after the sinks); the sink `pulsar` (sequence IDs from the
  record's position with broker deduplication, the key for routing, batched).
- **Done when**: fit's `sync/pulsar` tests pass ported against an in-process broker; interop with
  Pulsar 3.0 and 4.0 standalone on the benchmark host: a partitioned topic copied across kills ends
  with every message, each key's in order; a batch sent twice is stored once with deduplication.
- **Touches**: `akit-sync-pulsar` (new), `akit-config` (`sync/pulsar.rs`), `akit`, `tests/compat`,
  `docs/reference`.
- **fit**: `sync/pulsar`; I213.
- **Status**: done (2026-11-30, 8aed4fa0); see the progress log.

### I205 Sync XX: MQTT as a source and a sink

- **Do**: fit's I214 and its follow-up: an MQTT 3.1.1 and 5 client in `akit-sync-mqtt` (TLS, user
  and password, keep-alive, clean start or a session with its expiry, QoS 0, 1 and 2, topic filters
  and `$share`, version 5's properties both ways, topic aliases, receive maximum, packet size and
  in-flight bounds, will, `UNSUBSCRIBE`, enhanced authentication with SCRAM-SHA-1/256/512); the
  source `mqtt` (subscriptions in a persistent session, QoS 1 and 2 acknowledged only once the
  sinks have them, the topic as the namespace, the filters subscribed in the position, those
  dropped from `topics` unsubscribed); the sink `mqtt` (publish to a topic template at a QoS,
  retain, in-flight bounded).
- **Done when**: fit's `sync/mqtt` tests pass ported against an in-process broker; interop with
  Mosquitto 2 and EMQX 5 in 3.1.1 and 5 on the benchmark host: QoS 1 messages published while the
  pipeline is killed all arrive after its restart, QoS 2 once each.
- **Touches**: `akit-sync-mqtt` (new), `akit-config` (`sync/mqtt.rs`), `akit`, `tests/compat`,
  `docs/reference`.
- **fit**: `sync/mqtt`; I214.
- **Status**: done (2026-11-30, 40cd9765); see the progress log.

### I206 Sync: a SQL Server client, TDS, authentication and queries

- **Do**: fit's I215 in `akit-sync-mssql`'s `wire`: TDS 7.4 pre-login and LOGIN7 with SQL
  authentication; encryption `on` (TLS 1.2 inside the pre-login's packets, one record a packet,
  the certificate verified), `strict` (TDS 8: TLS first, ALPN `tds/8.0`) or `off` (none; a server
  that requires it refused), never login-only; batches and `sp_executesql` with typed parameters
  (fit's types from the record's values), stored procedures with their return status and output
  parameters, result sets row by row with every column type (fit's value types: integers int64,
  decimals and money exact text, dates and times in UTC or their offset, `uniqueidentifier`, PLP
  streams of the max types, `sql_variant`, varchar of the 1252 and UTF-8 code pages), bulk load
  (`INSERT BULK` with the table's own column types and collations), transactions through SQL
  with the descriptor from ENVCHANGE in every request's headers, cancellation by attention (its
  answer read within 10 s), `timeout` on every wait and write; Azure's routing ENVCHANGE followed
  once.
- **Done when**: fit's `sync/mssql/wire` tests pass ported against an in-process fake server (TLS
  inside the pre-login and TDS 8's, every type both ways, every token cut short, attentions
  answered late or never, a server closing or silent mid-result); interop with SQL Server 2019 and
  2022 in Docker (and 2025 for `strict`): every type round-trips, bulk load, a cancelled `WAITFOR`
  leaving no request on the server, a session killed mid-result an error, not a hang.
- **Touches**: `akit-sync-mssql` (new).
- **fit**: `sync/mssql/wire`; I215.
- **Status**: done (2026-11-30); see the progress log.

### I206b Sync: SQL Server's Windows and Entra ID authentication

- **Do**: the rest of fit's I215: the param `auth` (`method` `kerberos`, `ntlm` or `entra`, each
  with its own params); Kerberos in SPNEGO with mutual authentication (AS-REQ by password with
  encrypted-timestamp pre-authentication or by keytab, TGS-REQ, AP-REQ and AP-REP; AES with
  HMAC-SHA1 only, TCP to the KDC), written in akit as fit writes it, on akio-crypto; NTLMv2;
  Entra ID by the security token flavour (a service principal's secret or certificate assertion,
  a managed identity, or a token from an env var or file), tokens kept until five minutes before
  they expire, through akio's HTTP client. What akio-crypto lacks is an akio API request.
- **Done when**: fit's `krb5`, NTLM and Entra tests pass ported (RFC 3961/3962's vectors, an
  in-process KDC and acceptor, MS-NLMP's vectors, fake token endpoints); interop against an MIT KDC
  and SQL Server 2022 as fit's (the AP-REP checked).
- **Touches**: `akit-sync-mssql`, `akit-config` (`sync/mssql.rs`).
- **fit**: `sync/mssql/wire/krb5`, `ntlm.go`, `entra.go`; I215.
- **Status**: done (2026-11-30); see the progress log.

### I207 Sync: SQL Server as a source

- **Do**: fit's I216: the source `mssql`, changes from CDC's change tables
  (`cdc.fn_cdc_get_all_changes_*`) polled by LSN, each transaction's changes together, the LSN in
  the checkpoint, two capture instances of a table followed, a table added to CDC picked up, DDL
  from `cdc.ddl_history`; change tracking as the lighter option (keys, rows read back); a
  snapshot of each table by key without locks (snapshot isolation where on), handed over at the
  LSN read before it; varchar of other code pages cast to nvarchar in its queries, with a warning
  at discovery where CDC loses characters; a check that CDC is on, with the SQL that turns it on
  in its error; a job's chunks by key ranges.
- **Done when**: fit's `sync/mssql` source tests pass ported against the fake; interop with SQL
  Server 2019 and 2022: a snapshot under writes and the changes after it equal to the table
  across kills, by CDC and by change tracking; a table captured while running read whole and
  followed; a column added a DDL record; a table not captured failing the connection test with the
  `sp_cdc_enable_table` call.
- **Touches**: `akit-sync-mssql`, `akit-config` (`sync/mssql.rs`), `akit`, `tests/compat`,
  `docs/reference`.
- **fit**: `sync/mssql/source.go`, `snapshot.go`, `cdc.go`, `ct.go`; I216.
- **Status**: done (2026-11-30); see the progress log.

### I208 Sync: SQL Server as a sink

- **Do**: fit's I217: the sink `mssql`, `MERGE` upserts and deletes by key, bulk load for runs of
  inserts, the table's columns read and values cast to them, exactly once with the checkpoint kept
  in the sink's own table in the batch's transaction, a parallel sink for jobs.
- **Done when**: fit's sink tests pass ported; interop: changes in random batches written again
  from earlier records ending as the changes leave them, a pipeline killed at random points equal
  to a run without kills, every type copied, SQL Server to SQL Server.
- **Touches**: `akit-sync-mssql`, `akit-config` (`sync/mssql.rs`), `tests/compat`,
  `docs/reference`.
- **fit**: `sync/mssql/sink.go`; I217.
- **Status**: done (2026-11-30); see the progress log.

### I209 Sync: Doris and StarRocks as a sink and a source

- **Do**: fit's I218 in a new crate, `akit-sync-doris`, by I173's recipe; one module `doris` for
  both systems, `flavor` (`doris`, `starrocks`) naming the delete column and the partial update's
  header, the only parts that differ. The sink `doris`: each run of a batch's records for one
  table (the `table` template, `{namespace}`, `db.table` or `database`) a Stream Load, `PUT
  /api/{db}/{table}/_stream_load` (Go's `PathEscape` of each), through akio's asynchronous client
  (I177's pattern copied: the role's engine or one of the sink's own, the writer's thread waiting
  with `timeout`, 60 s, connecting by 10 s at most, its `Ctx` cancelling the request, answers read
  up to 16 MiB). `urls` in turn from the one that answered last (failover on a connection's error,
  a timeout, 502, 503, 504); basic authentication (`username`, `password_env`); TLS (`ca_file`,
  `cert_file`, `key_file`, `server_name`); `properties` sent as headers with every load, not the
  sink's own nor `Authorization`, `Content-Type`, `Content-Length`, `Host`. A frontend's redirect
  (301, 302, 303, 307, 308, at most three) is followed by the connection, not akio's client (which
  drops `Authorization` across origins), with the credentials and the body, never from https to
  http; 408, 429, 5xx and failures to answer sent again five times in all with fit's backoff (200
  ms doubling to 30 s, or a `Retry-After` of seconds). Rows as JSON (a row a line with
  `read_json_by_line` on Doris, an array with `strip_outer_array` on StarRocks) or CSV (`enclose`
  `"`, `escape` `\`, `trim_double_quotes` on Doris, null `\N`, StarRocks's `\\N`), times as
  `DATETIME` text in `time_zone`, dates as `DATE`, bytes in base64; the load names its columns,
  the union of the run's rows' (`columns`); a delete is the row before (or the key) with
  `__DORIS_DELETE_SIGN__` or `__op` set to 1, the column sent only in a run with a delete; `deletes:
  "ignore"`; `partial_columns` as Doris's `partial_columns` or StarRocks's `partial_update`;
  `Expect: 100-continue`. Runs bounded by `max_request_bytes` (16 MiB), a row larger failing its
  record. The label: `label_prefix` (`fit`), `_` and 40 hex digits of a SHA-256 of the database,
  the table, the first and last records' origins (or positions, placed by the nearest) and the
  count, fit's bytes; `Success` and `Publish Timeout` loaded, `Label Already Exists` of a
  `FINISHED`, `VISIBLE` or `COMMITTED` load loaded, of a running one asked again; a load refused
  for its rows (filtered rows, data quality, JSON parse) split in halves until the record is found,
  which fails for good, those before it loaded; anything else retried by the pipeline. `test` asks
  `/api/health`. The source `doris`: a table or a query read over MySQL's protocol (a frontend's
  `address`, `127.0.0.1:9030`, through akit-sync-mysql's client and its public API, TLS when
  `tls`) by keyset, `SELECT * FROM (inner) AS __fit WHERE (c > x) OR (c = x AND k > y) ORDER BY
  c, k LIMIT page_rows` (10,000), the bounds SQL literals; then, with `cursor`, polling every
  `poll_interval` (5 s); `snapshot: "never"` past `MAX(cursor)`; rows inserts, or deletes by
  `deleted_column`; a `DATETIME` cursor the commit time; values as fit's `syncmysql.WireValue`
  types them. The checkpoint fit's bytes (`{"after":["literal",...]}`), each literal checked when
  read back. `test` runs `SELECT 1` and the inner query with `LIMIT 0`. The params in akit-config
  (`sync/doris.rs`, `Source::Doris`, `SinkModule::Doris`), no longer refused as not supported yet.
- **Done when**: fit's `sync/doris` tests pass ported (`sink_test.go`: JSON, StarRocks and CSV
  loads through a stand-in frontend's redirect to a stand-in backend, labels refused as already
  loaded, bad rows found by splitting, Stream Load's answers, record errors, labels;
  `source_test.go`: pages, resume, polling, deletes, `snapshot: "never"`, errors, values;
  `mini_test.go`: the client against a small MySQL server), the labels checked against fit's
  `Label`, and fit's interop tests (`test/sync/olap_test.go`) ported, `#[ignore]`d, for the
  servers `AKIT_SYNC_DORIS_URL`/`_ADDR` and `AKIT_SYNC_STARROCKS_URL`/`_ADDR` name, against
  Doris 2.1.10 and StarRocks 3.4.8 on the benchmark host on epoll and io_uring.
- **Touches**: `akit-sync-doris` (new), `akit-config` (`sync/doris.rs`, `sync.rs`), `akit`
  (`sync_registry`), `tests/compat`, `docs/reference`, `tools/config-reference-notes.json`.
- **fit**: `sync/doris` (`sink.go`, `source.go`, `values.go` and their tests),
  `sync/internal/fibrest`, `test/sync/olap.sh`, `test/sync/olap_test.go`; I218.
### I210 Sync: Loki and OpenTelemetry logs as sinks

- **Do**: fit's I219 in two crates, as fit's two packages: `akit-sync-loki`, the sink `loki` and
  what the log sinks share (fit's `sync/internal`: `rest`, fibrest's connection; `tmpl`, the
  record templates and the time a field holds; `pb`, protocol buffers by hand), and
  `akit-sync-otlp`, the sink `otlp_logs`, on it. The connection (`rest::Conn`), over akio's
  asynchronous HTTP client as I177's (`conn.rs`'s pattern copied: the role's engine or one of its
  own; the writer's thread waiting, never an I/O thread, giving up once its `Ctx` is done; every
  request bounded by `timeout`, 60 s, connecting by 10 s at most, an answer by 16 MiB, no
  redirects): `urls` tried in turn (the one that answered last first, the next on a connection's
  error, a timeout, 502, 503 or 504), basic or bearer credentials from the environment, TLS with a
  CA of its own, a client certificate and a server name; a request sent again on no answer, 408,
  429 and 5xx, five times in all, waiting 200 ms doubling to 30 s or a `Retry-After` of seconds
  (30 s at most), on the `Ctx`'s sleep, then the pipeline's retry. The sink `loki`: the push API
  (`/loki/api/v1/push`), logproto's `PushRequest` compressed with akio-snappy (raw Snappy, as
  Promtail and Alloy send it) or Loki's JSON (`encoding`); a record's line its codec's (`line`
  by default, a trailing newline dropped); its time `timestamp_field`'s (a time, a date, Unix
  seconds to nanoseconds by size, RFC 3339 or a number in text, as fit's `TimeOf`), its commit
  time, or the write's, a nanosecond apart in a batch; its stream's labels the `labels` templates
  (`{field}`, `{$namespace}`, `{$op}`, `{$source}`, `{$key}`, `{$commit_time}`; `{"job": "akit",
  "namespace": "{$namespace}"}` by default, fit's job renamed by decision 037), sorted by name, a
  label whose value comes out empty left out, a record with none failing for good; the record
  before's stream taken when its values are the same; `structured_metadata` the same way; a batch
  pushed in order, a request for each run of one tenant (`tenant`, or `tenant_field`'s value, as
  `X-Scope-OrgID`; a line break or `|` failing the record) up to `max_request_bytes` (1 MiB), each
  stream's entries sorted by time in it (stable); a push refused 400 or 413 split in halves until
  the entry it refuses is found, which fails for good, those before it pushed; a line past the
  bound failing at once. Its connection test pushes a stream without entries as the tenant. The
  sink `otlp_logs`: OTLP/HTTP's `ExportLogsServiceRequest` to `/v1/logs` (added unless the URLs
  end in it: all or none), protobuf or JSON (`encoding`), gzipped by akio-deflate unless
  `compression` is `none`; `headers_file`'s header fields with every export; a record's body its
  codec's line or its row as a typed `AnyValue` (`body row`: a uint past int64, decimals, times,
  dates and JSON as text; a NaN refused in JSON only); its time `timestamp_field`'s or its commit
  time, none without, its observed time the export's; its severity `severity_field`'s (text
  numbered as OTLP numbers `trace` to `emerg`, kept as the text, or a number from 1 to 24);
  `trace_id_field` and `span_id_field` as 32 and 16 hex digits or the record fails; attributes
  and the resource's from templates (`akit.namespace` and `akit.op` by default, decision 037),
  records of one resource exported together, with `service.name` (`service_name`, fit's `fit` by
  default: the v1 freeze promises it) and `service.version` (akit's), under the scope `akit`; a
  batch in requests of up to `max_request_bytes` (4 MiB), one refused 400 or 413 split until the
  record is found; a partial success a warning on the `sync` logger; the connection test an empty
  export. The params in akit-config (`sync/loki.rs`, `sync/otlp.rs`: `SinkModule::Loki`,
  `SinkModule::OtlpLogs`, the record templates parsed when the config is read), no longer refused
  as not supported yet; fit's example `sync-files-to-loki` now valid.
- **Done when**: fit's `sync/loki` and `sync/otlp` tests pass ported against stand-in receivers on
  ports of 127.0.0.1 that decode both encodings (streams, labels, metadata, tenants, times, the
  bad record found by splitting, refusals, partial successes, typed bodies, paths and headers);
  the push's bodies byte for byte as fit's `appendProto` and `appendJSON` write them (printed by a
  test added to fit's package through `go test -overlay`); the connection's URLs in turn,
  credentials, retries with `Retry-After`, a stop during a request and during a backoff; TLS
  against an akio TLS server; a pipeline through the registry each; fit's interop tests
  (`test/sync/obs_test.go`: `TestLokiPush`, `TestLokiFilesAcrossKills`, `TestOTLPExport`,
  `TestOTLPFilesAcrossKills`) ported, `#[ignore]`d behind `AKIT_SYNC_LOKI_URL`,
  `AKIT_SYNC_OTLP_URL` and `AKIT_SYNC_OTLP_FILE`, passing on the benchmark host against Loki 3.5.5
  and the OpenTelemetry Collector contrib 0.137.0 on epoll and io_uring.
- **Touches**: `akit-sync-loki` and `akit-sync-otlp` (new), `akit-config` (`sync/loki.rs`,
  `sync/otlp.rs`, `sync.rs`), `akit` (`sync_registry`), `tests/compat`, `docs/reference`.
- **fit**: `sync/loki`, `sync/otlp`, `sync/internal/fibrest`, `sync/internal/pb`,
  `sync/internal/tmpl` (`record.go`), `test/sync/obs_test.go`, `test/sync/obs.sh`,
  `test/sync/otelcol/config.yaml`; I219.
### I211 Sync: InfluxDB and TDengine as sinks

- **Do**: fit's I220 in two new crates, one a fit package: `akit-sync-influxdb` (`sync/influxdb`)
  and `akit-sync-tdengine` (`sync/tdengine`), which uses the first as fit's tdengine package uses
  its influxdb one. The client both share is fit's `sync/internal/fibrest` for one URL
  (`akit_sync_influxdb::rest`, I177's `conn.rs` pattern copied: akio's asynchronous client on the
  role's engine or one of its own, the writer's thread waiting for the answer and giving up once
  its `Ctx` is done; `timeout` (30 s) a request, connecting by 10 s at most, answers read up to
  1 MiB, no redirects; TLS with `ca_file`, a client certificate and `server_name`; 408, 429 and
  5xx (and a connection's error) tried five times with fit's backoff, 200 ms doubling to 30 s,
  or the answer's `Retry-After`, the waits on the `Ctx`; `write_finding`: a batch refused written
  again record by record to find the record refused, which fails for good, safe because points
  are idempotent). The record-to-point mapping and the line protocol are the influxdb crate's
  (`point`): the measurement from a template (`{namespace}`, `{$namespace}`, `{field}`, `{{`), tags
  (sorted, as text; missing, null or empty ones left out) and fields from the row (every field but
  the tags and `time_field` when `fields` is left out, nulls left out, a point with none failing),
  the time from `time_field` (a time, a date, Unix nanoseconds, RFC 3339) or the commit time, or
  the time it is written; values as fit writes them (ints `i`, uints `u`, InfluxDB 1 `i` refusing
  past int64, TDengine `i64`, `u64`, `f64`; floats as Go's `'g'`, decimals as floats, NaN and
  infinities refused; any other value a string of its text, bytes in base64, maps and arrays as
  plain JSON), names and tags escaped, a line break or a trailing backslash refused, the time cut
  to `precision`. The sink `influxdb`: API v2 (`/api/v2/write`, `org`, `bucket`), v3
  (`/api/v3/write_lp`, `database`, `accept_partial=false`) or v1 (`/write`, `database`,
  `retention_policy`), `Authorization: Token` (v2, v1) or `Bearer` (v3) from `token_env`, or v1's
  basic authentication; gzipped (`gzip`, on), requests of at most `max_request_bytes` (4 MiB),
  400, 413 and 422 refusals; deletes and DDL left out (`deletes` `skip`) or failed (`fail`);
  `test` lists the bucket (v2), the databases (v3) or `SHOW DATABASES` (v1). The sink
  `tdengine`: mode `schemaless`, lines of TDengine's flavor to taosAdapter's
  `/influxdb/v1/write?db=&precision=`, or mode `sql`, one `INSERT INTO` a request with a clause a
  record, `` `db`.`sub` USING `db`.`stable` (tags) TAGS (...) (ts, columns) VALUES (...) `` to
  `/rest/sql`, the subtable from `subtable`'s template or `t_` and the MD5 of the series, values
  as SQL literals (strings quoted with `\'` and `\\`, NUL refused, bytes in base64); basic
  authentication; requests of at most `max_request_bytes` (1 MiB, TDengine's `maxSQLLength`);
  TDengine's errors read (`code` and `desc` of `/rest/sql`'s 200, `[0xNNNN]` of the schemaless
  500): 0x216, 0x2600-0x26ff but a table or database missing (0x2603, 0x2662), and 0x3000-0x3fff
  refused, any other tried again; `test` runs `SELECT SERVER_VERSION()` in the database. Both
  sinks write in parallel (a job's writers). The params in akit-config (`sync/influxdb.rs`,
  `sync/tdengine.rs`, `SinkModule::Influxdb`, `SinkModule::Tdengine`), with fit's `Provision`
  checks that need no environment or file, no longer refused as not supported yet; the secrets
  and TLS files read when the module loads.
- **Done when**: fit's `sync/influxdb` and `sync/tdengine` tests pass ported against stand-ins on
  a port of 127.0.0.1 (the lines byte for byte as fit's tests expect them, the APIs' paths,
  queries and headers, refusals found at their record, batches split, bad records, the params'
  refusals, the line protocol's values, flavors, precisions and times, the INSERTs, TDengine's
  answers), fit's client tests (`fibrest_test.go`: tries, `Retry-After`, a cancel while waiting,
  `WriteFinding`), and fit's interop tests (`test/sync/tsdb_test.go`) ported, `#[ignore]`d, for the
  servers `AKIT_SYNC_INFLUX2_URL` (with `_TOKEN`), `AKIT_SYNC_INFLUX3_URL` and
  `AKIT_SYNC_TDENGINE_URL` (with `_PASSWORD`) name, passing against InfluxDB 2.7, InfluxDB 3 Core
  and TDengine 3.3.6 on the benchmark host on epoll and io_uring: a batch written, then again
  from its middle and from its start, leaves each point once with its last value, and a point of
  the wrong type fails alone at its record. fit's MQTT-to-InfluxDB test waits for I205.
- **Touches**: `akit-sync-influxdb`, `akit-sync-tdengine` (new), `akit-config`
  (`sync/influxdb.rs`, `sync/tdengine.rs`, `sync.rs`), `akit-sync` (`json::append_float` and
  `json::parse_time` public), `akit` (`sync_registry`), `tests/compat`, `docs/reference`.
- **fit**: `sync/influxdb`, `sync/tdengine`, `sync/internal/fibrest`, `sync/internal/tmpl` and
  their tests, `test/sync/tsdb_test.go`, `test/sync/obs.sh`; I220.
- **Status**: done (2026-11-30); see the progress log.

### I212 Sync: vector databases as sinks: Milvus and Qdrant

- **Do**: fit's I221's sinks in two crates, as fit's two packages: `akit-sync-qdrant`, the sink
  `qdrant` and what the vector sinks share (fit's `sync/internal/vecutil`, with the parts of
  `fibrest` and `tmpl` they use: `vecutil`), and `akit-sync-milvus`, the sink `milvus`, on it;
  both over akit-sync-loki's `rest::Conn` (fibrest's connection, I210: akio's asynchronous HTTP
  client, the writer's thread waiting, never an I/O thread, giving up once its `Ctx` is done;
  `timeout`, 30 s, each, connecting by 10 s at most; TLS with a CA of its own, a client
  certificate and a server name; no redirects), each to its one `url`, over the databases' REST
  APIs as fit's (Qdrant's REST API, Milvus 2.4's RESTful API v2; neither's gRPC). The sink
  `qdrant`: inserts and updates upsert a point (`PUT /collections/<c>/points?wait=true`) of the
  row's `vector_field` (`embedding`: an array of ints, uints, floats and decimals, or JSON of an
  array of numbers; a NaN, an infinity, an empty array or anything else failing its record),
  `vector_name`'s named vector or the collection's one, and the row's other fields (or `payload`'s)
  as plain JSON; deletes delete it (`POST .../points/delete?wait=true`); its ID from the key: a
  single int not below 0 or uint as it is, a single UUID string as it is, lowercase, any other key
  a UUID made from the first 16 bytes of the SHA-256 of its text (fit's `vecutil.KeyText`: a map's
  values joined by `:`, `\` and `:` escaped, bytes in base64), version 8, the same each time; the
  `api-key` header from `api_key_env`; a 400, 413 or 422 a refusal; its connection test a `GET` of
  the collection, or of the list when `collection` is a template. The sink `milvus`: upserts the
  row as an entity (`/v2/vectordb/entities/upsert`) with `primary_key` (`id`) set from the key (an
  `Int64` from a single int or uint, a `VarChar` of any other key's text), the row's other fields
  (or `fields`'), in `database` when given; deletes by `pk in [...]`
  (`/v2/vectordb/entities/delete`), the keys written as the collection's primary key's type,
  which the sink describes (`collections/describe`) at the collection's first delete and keeps
  (1,024 collections at most, emptied past it; fit keeps every one), not kept when Milvus answers
  100 (no collection yet); `token_env` (an API key or `user:password`) or `username` and
  `password_env`, sent as `Authorization: Bearer`; a request sent again on no answer, 408, 429,
  5xx and Milvus's codes 1 to 9 (busy), five times in all, 200 ms doubling to 30 s or
  `Retry-After`'s seconds, on `Ctx::sleep`; a 400, 413, code 1100 or 1800 to 1899 a refusal, any
  other code an error to try again; its connection test describes the collection, or lists the
  collections. Both: a batch cut to each ID's last record (fit's `vecutil.Last`), by collection
  (`collection`, a name template of `{namespace}` (or `{$namespace}`) and fields, `{{` a brace,
  parsed when the config is read; Qdrant's refusing `/`, `\`, `?` and `#`), deletes, then upserts,
  in requests of up to `max_request_bytes` (8 MiB), a record larger failing at once; a refused
  request written again record by record to find the record refused (fit's
  `fibrest.WriteFinding`), which fails for good, `on_error` taking it, those before it written; a
  DDL record skipped; parallel writes. The collections are the user's, never made by the sinks
  (fit's decision 3 of I221). The params in akit-config (`sync/qdrant.rs`, `sync/milvus.rs`:
  `SinkModule::Qdrant`, `SinkModule::Milvus`, the connection's params in one `VectorConn`, the
  name templates as `CollectionPart`s), no longer refused as not supported yet. fit's `embed`
  transform came after the sinks (below).
- **Done when**: fit's `sync/qdrant`, `sync/milvus` and `sync/internal/vecutil` tests pass ported
  against stand-in servers on ports of 127.0.0.1 that keep points and entities (each ID's last
  record, deletes, named vectors, payloads and fields, string keys, credentials, the refused
  record found, the bad records, point IDs and primary keys, the key types of deletes, describe's
  answers, the provision errors); the requests byte for byte as fit's (printed by a test added to
  fit's packages through `go test -overlay`); retries with `Retry-After`, a busy Milvus, a stop
  during a request and during a backoff; a pipeline through the registry each; fit's interop tests
  (`test/sync/vector_test.go`: `TestQdrantConverges`, `TestMilvusConverges`,
  `TestMilvusDeleteKeyTypes`, and `TestEmbedToVectorsAcrossKills` without `embed`, its vectors set
  by the `fields` transform) ported, `#[ignore]`d behind `AKIT_SYNC_QDRANT_URL`,
  `AKIT_SYNC_MILVUS_URL` and `AKIT_SYNC_MILVUS_TOKEN`, passing on the benchmark host against Qdrant
  1.15.4 and Milvus 2.5.17 standalone on epoll and io_uring.
- **Touches**: `akit-sync-qdrant` and `akit-sync-milvus` (new), `akit-config` (`sync/qdrant.rs`,
  `sync/milvus.rs`, `sync.rs`), `akit` (`sync_registry`), `tests/compat`, `docs/reference`,
  `tools/config-reference-notes.json`.
- **fit**: `sync/qdrant`, `sync/milvus`, `sync/internal/vecutil`, `sync/internal/fibrest`
  (`WriteFinding`, `Secret`), `sync/internal/tmpl` (`Parse`, `Expand`, `Static`),
  `test/sync/vector_test.go`, `test/sync/obs.sh`, `sync/embed`; I221.
- **`embed`** (fit's I221's transform, done 2026-11-30): the crate `akit-sync-embed`, a
  `BatchTransform` on the pipeline's dispatcher thread. Of each insert, update and message whose
  row has one of `fields`, the texts are joined by `separator` and `POST {url}/embeddings`
  (OpenAI's API: `model`, `input`, `encoding_format: float`, `dimensions` when given, the body as
  Go's `json.Marshal` writes fit's) answers the vector set in `into` (`embedding`); a record with
  none of the fields, a delete, a DDL and a row that is not a map pass. A batch's texts not cached
  go each once in requests of `batch_records` (64), `max_parallel` (4) at once (the dispatcher and
  scoped threads of the batch's own, each waiting on akio's asynchronous client through
  `rest::Conn`, which gains `with_tls` and `with_max_response_bytes`), `attempts` (3) with
  fibrest's backoff, `timeout` (30 s), answers up to 64 MiB, vectors of 65,536 numbers at most; a
  failed request fails its records (`on_error`), one refused (400, 413, 422) is asked again text by
  text; a text past `max_text_bytes` fails its record; vectors cached by a SHA-256 of the model,
  the dimensions and the text within `cache_bytes` (32 MiB), least used dropped first; the key
  from `api_key_env` as `Authorization: Bearer`. Given no `url`, it calls `llm.proxy`'s API as the
  config writes it, on loopback, its certificate pinned when the API has one: akit-config hands
  `llm.proxy.api`'s address and certificate to each such `embed` when the config's files are merged
  (`EmbedProxy`), and refuses the config when it runs no `llm.proxy` with an `api` (fit's
  `Provision`) or its port is 0. akit-sync gains `Registry::transform_of` (a transform made of its
  config, as `sink_of`) and `Transform::bind`, the run's `Ctx`, so that a stop lets the requests
  go. Tests: fit's `TestEmbed`, `TestFailures`, `TestLLMProxy` (TLS pinned against an akio TLS
  server), `TestProvisionErrors` and `TestCache` ported against a stand-in API on port 0; the
  bodies byte for byte against Go's; a stop during a request; a pipeline (`generate`, `embed`,
  memory, the API's first answers 503); and a pipeline through akit's own `llm.proxy`, hub and
  node to a stand-in model (`tests/llm_proxy.rs`). fit's example `sync-postgres-to-vectors` is
  valid now.
- **Status**: done (2026-11-30), `embed` too; see the progress log.

### I213 Sync: the second round's families, CI and docs

- **Do**: the rest of fit's I222 (the matrix's second round is I199's, decision 343): fit's
  `test/sync/run.sh` as akit's `tests/sync/run.sh`, which runs the interop tests by family
  (`search`, `mysql`, `postgres`, `mongo`, `kafka`, `tidb`, `mq`, `mssql`, `olap`, `obs`,
  `matrix`) through each family's own script, with the servers of the search and obs families,
  which akit's tests left to fit's scripts, in `tests/sync/search.sh` and `tests/sync/obs.sh`;
  fit's `TestEmbedPostgresAcrossKills` and `TestInfluxDBFromMQTT` in `tests/sync-matrix`; a CI
  workflow of a job a family and the matrix's three; the guide's interop section. fit's harness
  scenarios of I222 (`rabbitmq-kafka`, `mqtt-kafka`, `mssql-kafka`, S6-S10) are I200's already,
  their runs the maintainer's (rule 30).
- **Done when**: every family passes on the benchmark host through `tests/sync/run.sh`; the
  workflow is CI's; the guide says how the interop runs.
- **Touches**: `tests/sync/run.sh`, `tests/sync/search.sh`, `tests/sync/obs.sh`,
  `tests/sync/otelcol`, `tests/sync-matrix`, `.github/workflows/sync-interop.yml`,
  `docs/guides/sync.md`.
- **fit**: `test/sync/run.sh`, `test/sync/obs.sh`, `test/sync/vector_matrix_test.go`,
  `test/sync/iot_test.go`, `.github/workflows/ci.yml`'s `sync-interop`, `sync-matrix.yml`; I222.
- **Status**: done (2026-12-01; decisions 344-347); see the progress log.

## Following fit's console

### I214 The console at fit 352b70dc

- **Do**: fit's workbench and config schema as of fit `352b70dc` (2026-12-03), the compatibility
  gate's pin moved with them (`tests/compat/update-fixtures.sh`): the redesign (sections, themes,
  drop zones, the old pages at `/legacy/`), every save reviewed before it is sent (fit's I243), a
  module's routes edited in its module (I245), common settings first (I246, the schema's
  `x-akit-common`), the assistant's status line, and pages of a feature this build lacks hidden.
  On akit's side: `GET /api/workbench`'s `built` (the IDs of `ROLES` and the Admin API's parts a
  build may leave out: `cache`, `cache.prefix`, `sync`; `null` on a role's own console); the page
  tool `page_fill` (level `edit`; checked in akit as fit's `checkPageFill`, then by the page),
  `page_edit` offered only while the page edits the config, `page_fill` only while it shows a form;
  the built-in skill `change-review`. fit's new handler `webdav` is refused as not supported yet
  (`FIT_HANDLERS`) until I216.
- **Done when**: the gate passes at the new pin; the assistant's tests cover `page_fill`'s checks,
  the tools offered on a form page and `change-review`'s run; `/api/workbench` answers `built`.
- **Touches**: `crates/akit-admin/console`, `crates/akit-admin/src/console/files.rs`,
  `crates/akit-admin/src/console/server.rs`, `crates/akit-admin/src/server.rs`,
  `crates/akit/src/lib.rs`, `crates/akit/src/main.rs`, `crates/akit-assistant/src/pagetools.rs`,
  `crates/akit-assistant/skills/change-review.md`, `crates/akit-config/src/model.rs`,
  `tests/compat`, `docs/guides/console.md`.
- **fit**: `app/workbench/web`, `admin/apps.go` `builtRoles`, `assistant/pagetools.go`,
  `assistant/skills/change-review.md`; I243, I245, I246, 4ba5bc0f, 366cae11, 59298825.
- **Not here**: fit's I244 (a module's code links only with the module) is I215; WebDAV
  (fit's I237-I242) is I216-I221.
- **Status**: done (2026-12-03; decisions 351-354); see the progress log.
### I215 A module's code links only with the module

- **Why**: the person asked (2026-12-03) that akit follow fit's I244 (fit's decision 038): a
  `main` that picks fit's modules links only them. akit's `akit build -without` left a crate's
  modules out of the registry, but the `akit` crate and `akit-admin` depended on every optional
  crate directly (their Admin API endpoints, console wiring and commands), so a static and proxy
  akit linked everything ([decision 045](decisions/045-optional-modules-link-alone.md)).
- **Do**: registries in a core crate, `akit-module`: `Package` (roles, `Command`s listed in `akit
  help`, a config check `akit validate`, `run` and reloads make, `GET /node` capabilities, an
  `admin` hook given `AdminSetup` and returning what it starts, `Running`, as fit's
  `cli.RegisterRunHook`), `Extras` between packages, and what commands share (`flags`,
  `adminclient`). akit-admin's own extension points: `Options::json_endpoints` (answered at once,
  bodies read as a config's), `drift` (`/config/check`), `capabilities`, `assistant` (a maker,
  `akit_admin::assistant`). Move, Rust's way (no `init`: `akit::standard()` lists the packages,
  each behind a Cargo feature of the `akit` crate named after its crate): `akit bt` and the
  endpoints to akit-bittorrent; `akit sync` to akit-sync (its role with the connectors in akit's
  `standard`); `akit media-token` and the media endpoints to akit-media; `akit cluster`, the
  manager and a member's link to akit-cluster; `/cache`, `/cache/purge` and the zones' drift to
  akit-cache; the assistant to `akit_assistant::attach`; the tunnel's, LLM's and WebRTC roles'
  packages to their crates. `akit build -without` turns the features off.
- **Done when**: `akit`'s core (no features), akit-admin and akit-module link no optional crate
  (`tests/no_optional_deps.rs`); the standard akit behaves as before; a build without a crate
  answers its paths 404, does not know its command and refuses a config that needs it, naming
  it; `docs/modules.md`'s `-without` row is one row.
- **Touches**: `crates/akit-module` (new), `crates/akit` (`standard.rs`, `main.rs`, `build.rs`,
  features), `crates/akit-admin` (`assistant.rs`, `check.rs`, `node.rs`, `server.rs`), and each
  optional crate's package.
- **fit**: `module/admin.go`, `module/command.go`, `module/console.go`, `module/adminapi`,
  `cli/adminclient`, `cli/runhook.go`, `cli/deps_test.go`; I244.
- **Status**: done (2026-12-03; decisions 355–365); see the progress log.


## WebDAV

fit's WebDAV track (its I237-I242, approved there on 2026-12-02) in akit, one iteration for each
of fit's, in fit's order. fit's handler is fib's `webdav.Handler` behind fit's config; akit's is
akio-webdav's `WebDav` behind the same config. What akio-webdav lacked for it (a bounded pool with
a wait, read-only serving, hidden names, no listings, bounds on XML bodies, PROPFIND answers and
locks, locks that belong to their user, RFC 4918 alone, a PUT hook, state shared between servers,
a lock system of one's own) is akio API request A333, on akio's main as `d95e4294` (akio's
ADR-232), the counterpart of fib's A105-A109. Config field names, defaults, errors, Admin API
answers, metric names and `GET /node`'s `webdav` capability are fit's; the compat gate checks the
config once the fit pin has fit's WebDAV schema (I214's bump to fit `352b70dc`).

| akit | fit | What |
| --- | --- | --- |
| I216 | I237 | the `webdav` handler |
| I217 | I238 | the lock principal, `user_dirs`, user lists |
| I218 | I239 | the Admin API, metrics and the console's WebDAV page |
| I219 | I240 | data-plane tests, real clients in CI, the guide |
| I220 | I241 | locks shared across instances (Redis) |
| I221 | I242 | a media library served read-only over WebDAV |

### I216 WebDAV: the `webdav` handler

- **Do**: fit's I237. The handler `webdav` (`http.handlers.webdav`) in a crate of its own,
  `akit-webdav`, so that a build leaves it out with the other modules it does not choose (I215):
  `root` (must be a directory), `prefix` (from the route's `match.path` when left out: the part
  before `*` when all its paths share it, else `/`), `read_only`, `dotfiles` (`allow` by default;
  `deny` hides names starting with a dot, 404, 403 as a destination, left out of listings; the
  handler's own names refused 403 either way), `max_upload_bytes`, `max_lock_timeout` (1h),
  `max_locks` (10000), `allow_propfind_infinity`, `max_propfind_responses` (100000),
  `max_xml_bytes` (1 MiB), `disk_io_timeout` (30s), `browse` (true). akio-webdav's `WebDav` with
  `extensions(false)` (fit serves RFC 4918 alone), every file system call on a bounded pool of
  its own (a pool for each `disk_io_timeout`, shared by the handlers with that timeout, as fit's
  decision 5), 503 with `Retry-After` past the wait; a `PUT` streamed to a temporary file and
  renamed over its target, held while more than akio-webdav's watermark waits. The config: the
  params read with fit's checks and messages, the field list in the compat gate's list, the
  schema chapter's fields. The `webdav` logger.
- **Done when**: fit's `TestProvisionErrors`, `TestRoutePrefix`, `TestServe` (every method under a
  prefix, work seen on the pool), `TestReadOnly`, `TestDotfilesDeny`, `TestLimits` and
  `TestOffloadRefuses` pass as akit tests on epoll and io_uring; fit's templates' `webdav` routes
  pass `akit validate`.
- **Touches**: `crates/akit-webdav`, `crates/akit-config` (`webdav.rs`), `crates/akit`
  (registration), `tests/compat`.
- **fit**: `handler/webdav/webdav.go`, `webdav_test.go`; I237.
- **Status**: done (2026-12-03; decisions 366-371); see the progress log.

### I217 WebDAV: the lock principal, `user_dirs`, user lists

- **Do**: fit's I238. The user is who the route's middleware let in (`basic_auth`'s user,
  `client_cert`'s subject, `forward_auth`'s), set by those middlewares for the handler
  (`Context::set_local`) and given to akio-webdav as `principal`, so a lock is its user's.
  `read_only_users` and `write_users` (a user in both is a config error): two `WebDav`s on one
  state, writable and read-only. `user_dirs`: each user a `WebDav` on `root/<user>`, made on their
  first request on the pool, kept for the life of the config, at most 10000 (503 past it), the
  homes' locks one bounded table, each home's scoped by its name; no user, or a name that cannot
  be a directory on every platform or differs only in case from one served before, 403. The
  route warning fit's `AuthenticationAdvised` gives: a writable webdav, or one with `user_dirs`
  or `write_users`, on a route with no authenticating middleware, warned by `akit validate`,
  `akit run` and the Admin API.
- **Done when**: fit's `TestUserDirs`, `TestUserDirsNotADirectory`, `TestUserLists`,
  `TestUserListErrors`, `TestPrincipal`, `TestAuthenticationAdvised`, `TestScopedLocks` and
  `TestRouteAuthenticationWarning` pass as akit tests.
- **Touches**: `crates/akit-webdav`, `crates/akit-middleware` (the user for the handler),
  `crates/akit-config` (the warning).
- **fit**: `handler/webdav/webdav.go`, `users_test.go`, `routeauth_test.go`; I238.
- **Status**: done (2026-12-03; decisions 372-375); see the progress log.

### I218 WebDAV: the Admin API, metrics and the console's WebDAV page

- **Do**: fit's I239. A share per root, held by every webdav handler serving it and kept across
  reloads while a config serves it (akio-webdav's `state`/`with_state`): its locks, so they
  outlive a reload and two routes on one directory see each other's, its counters (requests by
  method, bytes up and down, PUTs ok and failed, 503s of the pool) and the pool for the queue
  gauge. The Admin API: `GET /webdav`, `GET /webdav/locks[?root=]`, `DELETE
  /webdav/locks/{token}`; metrics `fit_webdav_requests_total`, `_bytes_total`, `_puts_total`,
  `_locks`, `_overloaded_total`, `_pool_queued`; `GET /node`'s capability `webdav`, through a
  registry the Admin API reads, so that a build without `akit-webdav` carries none of it;
  `POST /hash-password` (capability `hash_password`), at most two at once. The console's WebDAV
  page is fit's workbench file, served as I214 serves the rest.
- **Done when**: fit's `TestShareAcrossReload`, `TestAdminEndpoints`, `TestOffloadRefuses` (503s
  counted), the admin's `TestAdminExtension` and `TestHashPassword` pass as akit tests; the
  console shows the page with `webdav` built in.
- **Touches**: `crates/akit-webdav`, `crates/akit-admin`, `crates/akit-runtime` (the registry).
- **fit**: `handler/webdav/share.go`, `share_test.go`, `admin/hashpassword.go`,
  `admin/extension_test.go`, `module/admin.go`; I239.
- **Status**: done (2026-12-03; decisions 376-380), the console's page with I214's re-sync; see the
  progress log.

### I219 WebDAV: data-plane tests, real clients in CI, the guide

- **Do**: fit's I240. Rule 18 for the handler through the akit binary behind `basic_auth`, over
  HTTP/1.1 and h2c: 12 MiB uploads by length and chunked, ranges, uploads past
  `max_upload_bytes` 413 with the target unchanged, a copy and a Depth-infinity PROPFIND; a slow
  uploader and a slow downloader while PROPFINDs are answered; uploads, a download and a PROPFIND
  cut midway, no temporary file left; `user_dirs` behind `basic_auth`; the disk as the slow
  upstream (`TestSlowDisk`: every worker held, the requests past them 503 with `Retry-After`
  about `disk_io_timeout` after they came). litmus, rclone and cadaver against akit
  (`AKIT_WEBDAV_CLIENTS=1`) in a CI job of their own. The guide `docs/guides/webdav.md` and its
  Chinese twin.
- **Done when**: the tests pass on epoll and io_uring; litmus passes every suite through akit;
  the guide is linked from both READMEs.
- **Touches**: `crates/akit/tests`, `crates/akit-webdav/tests`, `.github/workflows`,
  `docs/guides`.
- **fit**: `test/e2e/webdav_test.go`, `webdav_clients_test.go`, `handler/webdav/slowdisk_test.go`,
  `docs/webdav.md`; I240.
- **Status**: done (2026-12-03; decisions 381-383); see the progress log.

### I220 WebDAV: locks shared across instances

- **Do**: fit's I241. `shared_locks` (`redis`, `prefix`, `name`, `request_timeout`): a share's
  locks in Redis as fit keeps them (a hash of token to lock, a sorted set of `<root>\0<token>`,
  one of expiries; each operation one Lua script on Redis's clock, conflicts checked as
  akio-webdav's `MemLocks` does, every instance's locks bounded by `max_locks`), an akio-webdav
  `LockSystem` of akit's, up to 16 connections a share, a 2 s timeout, a second's back-off after a
  failure; 503 with `Retry-After` while Redis is out of reach, GET and PROPFIND served. The
  Admin API answers `/webdav/locks` 503 then; `GET /webdav` gains `locks_in`.
- **Done when**: fit's `TestLockConformance`, `TestSharedLocksAcrossInstances`,
  `TestSharedLocksRedisDown` and the `shared_locks` errors pass as akit tests (Redis in Docker,
  skipped without it).
- **Touches**: `crates/akit-webdav`, `crates/akit-config`.
- **fit**: `handler/webdav/redislocks.go`, `redislocks_test.go`; I241.
- **Status**: done (2026-12-03; decisions 384-387); see the progress log.

### I221 WebDAV: a media library served read-only

- **Do**: fit's I242. `webdav`'s `library`, in `root`'s place: an akio-webdav `FileSystem` of
  the library's catalog, the files of items that can be served at their paths under their roots,
  roots merged, the tree built once per catalog; Stat and listings from memory; a file opened
  through the library's checks (changed since the scan 404, out of its root 403) on the library's
  own pool; read-only (`DAV: 1`); 503 with `Retry-After` before the library is loaded. The
  params that would write or lock refused with it.
- **Done when**: fit's `TestLibraryView`, `TestLibraryNotReady`, `TestLibraryPoolBusy` and
  `TestLibraryParams` pass as akit tests.
- **Touches**: `crates/akit-webdav`, `crates/akit-media` (the library's files).
- **fit**: `handler/webdav/library.go`, `library_test.go`, `medialib/pool.go`; I242.
- **Status**: done (2026-12-03; decisions 388-389); see the progress log.

## akio v1.0.0 & fit follow-up (I222–I233)

### I222 akio v1.0.0 upgrade and fit recent limits, resilience, cache & LLM key defaults

- **Do**: Upgrade all workspace `akio*` dependencies to `tag = "v1.0.0"` (`b773dac40be4351ea3468f47268ead826c5ed46e`),
  switching `akio` to `package = "akio-rs"`, bumping workspace MSRV to `1.88`, updating
  `akit_runtime::AKIO_REV`, and adapting akit to akio v1.0.0's stricter security defaults
  (explicit `akio-bittorrent` allow-all peer/tracker filter when no `access` policy is set,
  inline HLS key serving without custom `uri`, WHIP/WHEP session credential binding, RTSP Basic
  explicit opt-in, TURN minimal unauthenticated 401/438 challenges). Follow up on fit's recent
  limits, resilience, and self-contained fixes from `f76bc33b..6ddde2ca`:
  - `limits.max_streamed_body_bytes` (default 1 GiB; inherits explicit `max_body_bytes` when
    omitted; separate buffered vs streamed enforcement in `akit-listener`, rebind on reload);
  - resilience limits: `limits.max_chunks` (config + reload rebind; engine enforcement tracked in
    A334), `limits.max_http2_streams`, `limits.http2_stream_reset_burst` /
    `limits.http2_stream_reset_rate` mapped to `H2Config`, and `static` handler `max_ranges` (416
    past the cap);
  - top-level `cache` defaults (`max_size`, `default_ttl`, `lru`, with `lru: false` keeping
    existing entries and dropping new ones on full shards without writing to disk);
  - HLS `with_query` stripping signed-URL / grant credential query parameters before attaching a
    new token/grant;
  - `llm.proxy` `/proxy/keys/create` accepting editable `id`, `created_at`, and `hash` (to
    register a held key without generating a secret), with shape and duplicate-ID checks.
- **Done when**: unit and integration tests for all touched crates, compat gate, `cargo fmt`,
  `cargo clippy --all-targets -- -D warnings`, and `cargo deny check` pass.
- **Touches**: `Cargo.toml`, `crates/akit-runtime`, `crates/akit-config`, `crates/akit-listener`,
  `crates/akit-handler`, `crates/akit-cache`, `crates/akit-llm`, `crates/akit-media`,
  `crates/akit-bittorrent`, `crates/akit-webrtc`, `docs/akio-api-requests.*`.
- **fit**: `c94443f8`, `149855c5` (cache defaults), `d99a2126` (limits/static), `6ddde2ca`, and
  `streaming/handlers.go` credential stripping.
- **Status**: done (2026-12-25); see the progress log.

### I223 Tunnel transports: KCP, HTTP/2, and links per endpoint

- **Do**: fit's I253 and I255. Add KCP (`akio-kcp`) and HTTP/2 (`akio-http`) transports for
  tunnel hub/node/proxy links with shared bounded send queues, and support configuring multiple
  links per endpoint per protocol (`links`).
- **fit**: I253, I255 (`659f336d`).
- **Status**: done (2026-12-26); see the progress log.

### I224 Admin API tokens in store and encrypted Admin API tunnel

- **Do**: fit's I251 and I254. Store and manage issued Admin/cluster API tokens in the encrypted
  store alongside `token_file`, and serve/manage an encrypted tunnel to the Admin API
  (`admin.tunnel`) from the API tokens workbench page.
- **fit**: I251 (`1d08ca55`), I254 (`7d587200`).
- **Status**: done (2026-12-26); see the progress log.

### I225 Top-level `hosts`, shared `certificates`, and listener/role `disabled` flags

- **Do**: fit's `3dca5f0a` and I256–I259. Add the top-level `hosts` registry, top-level
  `certificates` shared across every TLS listener, generated auto-HTTPS listener tagging, and
  `disabled` flags for certificates so entries can be toggled while keeping settings.
- **fit**: `3dca5f0a`, I256–I259 (`149855c5`, `e053ae6f`, `afc28f77`, `88b59a0e`, `9b1e5d76`).
- **Status**: done (2026-12-26); see the progress log.

### I226 ACME CA presets and ZeroSSL External Account Binding (EAB)

- **Do**: fit's I262. Add `acme.external_account_binding` (`kid`, `hmac_key` base64url HS256
  JWS on `newAccount`) and named CA directories (Let's Encrypt, ZeroSSL, Custom) in `akit-config`
  and `akit-tls`.
- **fit**: I262 (`ca9c5f63`, `2c9a8574`, `99043dc4`, `06cd4fe8`).
- **Status**: done (2026-12-26); see the progress log.

### I227 AI assistant: WebDAV tools, new skills, and `config_sources`

- **Do**: fit's I252. Bring the assistant's prompt, WebDAV tools, `config_sources` tool, and the
  new built-in skills (`service-discovery`, etc.) in line with fit.
- **fit**: I252 (`b64bd414`, `dce0e512`).
- **Status**: done (2026-12-26); see the progress log.

### I228 AI assistant: `write` level and always-confirmed saves

- **Do**: fit's I260 and I263. Implement the `write` permission level (`config_write`,
  `proposal_apply`, `page_save`), confirmation cards, `write` audit entries, and always-confirm
  saves (retiring `confirm_writes` with a deprecation warning on legacy configs/stores).
- **fit**: I260 (`2190f2ae`..`af66cf16`), I263 (`99046291`..`c203014f`).
- **Status**: done (2026-12-26); see the progress log.

### I229 AI assistant: `admin_exec` and cluster member execution

- **Do**: fit's I261. Implement the `admin_exec` tool (direct `GET`, confirmed & audited writes,
  protected path refusal, JSON redaction matching `config_get`, and cluster manager forwarding via
  `MemberExec` with cluster audit).
- **fit**: I261 (`16b25483`..`131760bf`).
- **Status**: done (2026-12-26); see the progress log.

### I230 Workbench sync and compatibility gate pin to fit `6ddde2ca`

- **Do**: fit's I250, I256–I259, version/history naming (`v<n>-<hash>`), LLM proxy key-create UI
  defaults (`6ddde2ca`), and cluster member console switcher (`702dfbfc`). Move
  `tests/compat/fixtures/PINS` from `f76bc33b` to `6ddde2ca`, fold post-pin fields (`*_POST_PIN`)
  into the main field lists and `supported.txt`, regenerate the config reference and v1 freeze
  additions, and sync `crates/akit-admin/console`.
- **fit**: I250 (`913a965a`), `01975cba`..`6ddde2ca`.
- **Status**: done (2026-12-26); see the progress log.

### I231 Disabled listeners, disabled roles, and assistant master switch

- **Do**: Implement `listeners[].disabled` (omitted from effective listeners and bind clash checks
  while routes and hosts keep referencing them), top-level `disabled` (role IDs kept in config
  without running or binding, stopped/started on reload in `akit-roles`), and
  `admin.assistant.enabled` (console always mounts the `ai` module when `admin.console` is set,
  off by default without `admin.assistant`, toggled at runtime via `POST /api/m/ai/state` and
  persisted in `admin.store`, exposed in `GET /api/workbench` as `assistant: {enabled, level}`,
  and gated across chat and MCP).
- **Status**: done (2026-12-27); see the progress log.

### I232 BitTorrent category `media_library` rescan on completion

- **Do**: Implement `bittorrent.client.categories[].media_library` in `akit-config` (validated
  against top-level `media_library`) and `akit-bittorrent` (triggering `Library::rescan` on the
  engine's media library when a torrent in that category completes). Brings the compatibility gate
  to 79/79 valid (0 refused).
- **Status**: done (2026-12-27); see the progress log.

### I233 Upstream `deny_internal` and Kubernetes `allow_external_name_services`

- **Do**: Implement `upstreams[].deny_internal` across `akit-config`, `akit-upstream` (HTTP/1.1,
  H2, TCP/HTTP health probes), and `akit-l4` (TCP/UDP relays), refusing loopback, link-local
  (cloud metadata), unspecified, multicast, and host-local targets before sending bytes; implement
  `providers[].kubernetes.allow_external_name_services` in `akit-config` and `akit-provider`,
  emitting `deny_internal: true` on ExternalName Service upstreams while refusing `localhost` and
  literal internal IP ExternalNames.
- **Status**: done (2026-12-27); see the progress log.
