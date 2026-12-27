# akit 开发计划

[English](dev-plan.md) | [简体中文](dev-plan.zh-CN.md)

本计划把 [路线图](roadmap.zh-CN.md) 拆成一系列小迭代。每个迭代是一份能在一次工作会话、一个 commit 或 PR
内完成的工作：小到它涉及的代码、文档和测试能放进一次上下文。

- [如何进行一次迭代](#如何进行一次迭代)
- [工作区结构](#工作区结构)
- [索引](#索引)
- [基准与优化状态](#基准与优化状态)
- [M0 基础](#m0-基础)
- [M1 代理核心](#m1-代理核心)
- [M2 动态配置与 TLS](#m2-动态配置与-tls)
- [M3 网关能力](#m3-网关能力)
- [M4 平台集成](#m4-平台集成)
- [M5 缓存与扩展](#m5-缓存与扩展)
- [1.0](#10)
- [1.0 之后](#10-之后)
- [WebDAV](#webdav)

## 如何进行一次迭代

**选一个。** [开发进度](progress.zh-CN.md) 说明了当前进展和下一个迭代。否则在 [索引](#索引) 中取第一个状态为
`todo`、且依赖全部为 `done` 的迭代。彼此没有依赖的迭代可以在不同分支上并行进行。

**只读需要的内容。** 一次会话从以下内容开始：

1. [开发进度](progress.zh-CN.md)、本文件的索引和该迭代自己的小节；
2. [设计原则](roadmap.zh-CN.md#设计原则) 和 [开发规则](rules.zh-CN.md)；
3. **涉及** 中列出的 crate，**参考** 中列出的 akio crate 和文档，以及 **fit** 中列出的 fit 包：fit 的代码、
   测试和文档就是要实现的内容的规格。

**移植，不重新发明。** 迭代会遇到的每个问题，fit 都已经遇到过。它的决定说明（`fit/docs/decisions`）、测试和
配置参考说明了 akit 应该做 *什么*；akit 改变的是 *怎么做*（akio 的回调、Rust 的所有权），保留 *做什么*。akit
必须与 fit 不同时，由该迭代在决定说明中记录原因。

**保持小。** 目标是改动不超过约 1500 行（含测试）。如果迭代比预想的大，就停在一个可用、有测试的位置，把剩余部分
在两个计划文件中拆成新的迭代（`I17b` 等），然后完成当前迭代。

**收尾到位。** 迭代完成的条件是：

- **完成标准** 中的各项都满足；
- `cargo fmt --check`、`cargo clippy --all-targets -- -D warnings` 以及它涉及的 crate 的测试通过，在 macOS
  上以及 Linux 的 epoll 和 io_uring 上都通过；
- 请求路径上没有任何操作阻塞 I/O 线程，并且 [开发规则](rules.zh-CN.md) 的每一条都满足；
- 在同一个 commit 中把索引里的状态改为 `done`，两个计划文件都要改；
- 两个 progress 文件都记录做了什么、如何验证、与计划的差异，以及下一个迭代；
- 迭代中做出的决定写成 `docs/decisions/NNN-title.md` 及其中文版。

**会话提示词。** 可以用下面的话开始一次会话：

> 实现 docs/dev-plan.md 中的迭代 IXX。先读 docs/progress.md、索引和该迭代的小节、docs/rules.md，以及它指向的
> fit 代码和测试。遵守开发规则；完成后更新两个计划文件和两个 progress 文件。

**akio 不足时**，迭代先做不依赖该缺口的部分，把缺口写进 [akio API 需求](akio-api-requests.zh-CN.md)，临时措施
记录在 progress 文件中。

## 工作区结构

I01 建立、后续迭代逐步填充的结构。名字可以调整，但每个迭代应该尽量少地涉及这些 crate。表中同时给出 fit 中承担
相同职责的包，供参考。

| Crate | 职责 | fit |
| --- | --- | --- |
| `akit` | 可执行文件：`run`、`validate`、`adapt`、`fmt`、`store`、`build` | `cmd/fit`、`cli` |
| `akit-config` | 配置模型，JSON、YAML 和 .conf 的严格读取器，校验 | `config`、`schema` |
| `akit-runtime` | 模块注册表、编译、运行时图及其替换 | `runtime`、`module` |
| `akit-listener` | 监听器，TLS 和 QUIC 入口，mux | `listener` |
| `akit-router` | 匹配器、优先级、表达式语言 | `router` |
| `akit-middleware` | 内置中间件 | `middleware` |
| `akit-handler` | `respond`、`static`、`redirect`、FastCGI 等 handler | `handler` |
| `akit-proxy` | HTTP、WebSocket 和 gRPC 反向代理 | `handler/proxy` |
| `akit-upstream` | 上游连接池、负载均衡、健康检查 | `upstream` |
| `akit-l4` | TCP 和 UDP 代理、SNI 分流、PROXY protocol | `l4` |
| `akit-tls` | 证书：文件、ACME、存储、OCSP、按需签发 | `tlsmgr` |
| `akit-admin` | Admin API、控制台及其登录（I89–I91）、文件 provider | `admin`、`app/console`、`login`、`app/workbench` |
| `akit-module` | 可选 crate 给命令行和 Admin API 增加的东西，命令的参数和 Admin API 客户端（I215） | `module`、`cli/adminclient` |
| `akit-provider` | Docker、Kubernetes、Consul、etcd | `provider` |
| `akit-observe` | 日志、指标、追踪 | `observe`、`logs` |
| `akit-cache` | 响应缓存 | `handler/cache` |
| `akit-plugin` | WASM 插件 | `plugin` |
| `akit-access` | 访问控制列表：编译成区间的允许和拒绝列表、策略（I85） | `access` |
| `akit-roles` | 网关之外的角色：链路 token（I99）、运行它们的宿主（I100） | `app`、`internal/linktoken` |
| `akit-webrtc` | WebRTC 角色：TURN 服务器、WHIP 和 WHEP、媒体代理（I110–I114） | `webrtc` |
| `akit-cluster` | 集群管理：管理其他 akit 的管理端、其成员及其状态（I132） | `cluster` |
| `akit-webdav` | `webdav` 处理器：基于 akio-webdav，经 WebDAV 提供目录（I216–I221） | `handler/webdav` |
| `tests/e2e` | 可执行文件的端到端测试 | `test/e2e` |
| `tests/compat` | fit 配置兼容性门禁：固定夹具、字段清单 | `templates`、fit-examples |
| `bench` | 基准框架、场景和报告 | `bench` |

## 索引

状态：`todo`、`doing` 或 `done`。下一个可用的迭代编号是 I120（为日志路线和访问控制列表路线预留的 I84 和 I88 未使用；I95 和 I96 为控制台路线预留；I97 改名了 fit 的对外名字；I98–I109、I102b、I102c、I102d、I103b、I109b、I109c 和 I109d 是隧道与 LLM 路线；I110–I114 是 WebRTC 路线，I115–I119 为它预留）。

| ID | 迭代 | 依赖 | 状态 |
| --- | --- | --- | --- |
| **M0** | | | |
| I01 | 工作区骨架与 CI | — | done |
| I02 | 配置模型 v0 与严格的 JSON 读取器 | I01 | done |
| I03 | 核心 trait 与模块注册表 | I01 | done |
| I04 | 运行时图及其替换 | I02, I03 | done |
| I05 | `akit run`：监听器与 `respond` | I04 | done |
| I06 | CLI、信号与优雅关闭 | I05 | done |
| I07a | 兼容性门禁 I：固定夹具、字段清单、测试框架 | I01 | done |
| I07b | 兼容性门禁接入 validate | I02, I07a | done |
| I08 | 基准框架与基线 | I05 | done |
| **M1** | | | |
| I09 | 从文件加载证书的 TLS 入口 | I05 | done |
| I10 | HTTP/3 入口 | I09 | done |
| I11 | 路由 v1：host 与 path | I04 | done |
| I12 | 静态文件 I | I11 | done |
| I13 | 静态文件 II | I12 | done |
| I14 | 基于 HTTP/1 客户端的上游连接池 | I04 | done |
| I15 | 反向代理 I：请求与头处理 | I11, I14 | done |
| I16 | 反向代理 II：流式 body 与联动背压 | I15 | done |
| I17 | 反向代理 III：超时、取消、trailer | I16 | done |
| I17b | 反向代理 III b：响应头与空闲超时、响应头之前的取消、写停滞 | I17、akio A36–A38 | done |
| I18 | HTTP/2 与 h2c 上游 | I17 | done |
| I18b | HTTP/2 上游 II：由 akio 重置、计时和控制节奏的流 | I18、akio A51–A53、A66 | done |
| I19 | 负载均衡 v1 | I14 | done |
| I20 | 被动健康检查 | I19 | done |
| I21 | 访问日志 | I15 | done |
| I22 | SIGHUP 重载 | I06 | done |
| I23 | .conf 读取器 | I02 | done |
| I24 | YAML 读取器 | I02 | done |
| I25 | M1 一致性测试与报告 | I09–I24 | done |
| **M2** | | | |
| I26 | Admin API I：加载、读取、版本 | I22 | done |
| I27 | Admin API II：局部修改、回滚、认证 | I26 | done |
| I28 | 运行时的监听差量 | I26, A1 | done |
| I29 | 文件 provider | I26 | done |
| I30 | 证书管理与存储 | I09 | done |
| I31 | ACME I：账户、订单、HTTP-01 | I30 | done |
| I32 | ACME II：TLS-ALPN-01、续期、OCSP | I31 | done |
| I33 | 默认 HTTPS | I32 | done |
| I34 | 按需 TLS | I33, A2 | done |
| I35 | 主动健康检查 | I20 | done |
| I36 | 负载均衡 v2 | I19 | done |
| I37 | Prometheus 指标 | I15 | done |
| I38 | M2 退出：频繁替换测试与 staging 证书 | I26–I37 | done |
| **M3** | | | |
| I39 | 匹配器 v2 与表达式 | I11 | done |
| I40 | 重写、跳转与头处理 | I39 | done |
| I41 | 限流、并发与大小限制 | I39 | done |
| I42 | Basic 认证与 mTLS | I39 | done |
| I43 | ForwardAuth | I42 | done |
| I44 | JWT 与 JWKS | I42 | done |
| I45 | 重试、熔断、按路由超时 | I17 | done |
| I46 | 加权服务、镜像、故障转移 | I45 | done |
| I47 | 压缩 | I16 | done |
| I48 | fit 的其余中间件 | I40 | done |
| I49 | WebSocket 代理 | I17 | done |
| I50 | gRPC 代理 | I18 | done |
| I51 | TCP 与 UDP 代理 | I05 | done |
| I51b | eBPF sockmap 中转 | I51 | done |
| I52 | SNI 分流与 PROXY protocol | I51, A4, A5 | done |
| I53 | 一个端口多种协议 | I52 | done |
| I54 | 上游 TLS | I18 | done |
| I55 | SOCKS 与 CONNECT | I53 | done |
| I56 | M3 退出 | I39–I55 | done |
| **M4** | | | |
| I57 | Provider 框架与生效配置 | I29 | done |
| I58 | Docker provider | I57 | done |
| I59 | Kubernetes Ingress | I57 | done |
| I60 | Kubernetes Gateway API 与一致性测试 | I59 | done |
| I61 | Consul 与 etcd | I57 | done |
| I62 | 共享证书存储 | I30, I61 | done |
| I63 | 仪表盘 | I37 | done |
| I64 | OpenTelemetry | I37 | done |
| I65 | 打包 | I06 | done |
| I66 | M4 退出 | I57–I65 | done |
| **M5** | | | |
| I67 | 缓存 I：内存层与 RFC 9111 | I17 | done |
| I68 | 缓存 II：磁盘层、缓存锁、stale | I67 | done |
| I69 | 缓存 III：清除与标签 | I68, I27 | done |
| I70 | `akit build` | I03 | done |
| I71 | WASM I：运行时与 ABI | I03 | done |
| I72 | WASM II：Proxy-Wasm 子集 | I71 | done |
| I73 | `akit adapt` 与 `akit fmt` | I23, I24 | done |
| I74 | nginx 与 Caddyfile 转换器 | I73 | done |
| I75 | FastCGI | I16 | done |
| I76 | M5 退出 | I67–I75 | done |
| **1.0** | | | |
| I77 | Fuzz | I56 | done |
| I78 | 配置参考与指南 | I76 | done |
| I79 | v1 冻结与兼容性 | I78 | done |
| I79b | 门禁仍拒绝的网关示例：`limits.max_pending_bytes`、只有 h2c、按接受的连接计数的 `max_conns` | I79、akio A214、A168、A215 | done |
| I80 | 为安全审查做好准备 | I77, I79 | done |
| I80b | 安全加固：威胁模型的局限与审查的发现 | I80、审查 | doing |
| **1.0 之后** | | | |
| I81 | 日志文件：按大小和时间切割、保留、压缩；`access_log.rotate` | I21 | done |
| I82 | akit 自身的日志：fit 的 `log`，其日志器、格式、文件与时区 | I81 | done |
| I83 | 重载时的日志文件，以及 Admin API 的 `/logs` | I82、I27 | done |
| **1.0 之后：访问控制列表** | | | |
| I85 | 访问控制列表 I：列表、监听器和路由 | I79、akio A3 | done |
| I86 | 访问控制列表 II：服务与正向代理 | I85 | done |
| I87 | 访问控制列表 III：Admin API 与配置参考 | I85 | done |
| **1.0 之后：控制台与加密的 store** | | | |
| I89 | 控制台 I：`admin.console` 及其登录：用户、锁定、会话；`akit hash-password` | I87 | done |
| I90 | 控制台 II：控制台的服务器：TLS、访问控制、CSRF 与来源、进程内的 Admin API | I89, I27 | done |
| I91 | 控制台 III：页面：fit 的工作台、schema、原文编辑器和导入导出、“日志”页面 | I90, I83 | done |
| I92 | 非回环地址上带 TLS 的 Admin API（L1） | I27 | done |
| I93 | 加密的 store I：`fitstore` 格式、`admin.store`、`akit store export` 和 `import` | I90, akio A230, A231 | done |
| I93b | 加密的 store II：`akit run` 把配置保存在其中；控制台的密码修改；`/config/export` 和 `/config/import` 的 `store` 格式 | I93 | done |
| I93c | 加密的 store III：`akit run -admin`、配置文件旁边的 store | I93b | done |
| I94 | 文件变化时重新读取 Admin API 和控制台的证书 | I92 | done |
| **1.0 之后：akit 的名字** | | | |
| I97 | akit 的名字：对外凡写 "fit" 的名字都改为 "akit"（决定 037） | I91, I92 | done |
| **1.0 之后：隧道与 LLM** | | | |
| I98 | 隧道与 LLM I：配置中的 `tunnel` 和 `llm` | I79 | done |
| I99 | 链路 token：`akitt1.` token、证明、登记表和管理 | I98 | done |
| I100 | `akit run` 中的角色：在监听器的引擎上启动、迁移和停止；一个地址，一个服务器；Admin API 的 `/tokens` 和 `akit token` | I99, I27 | done |
| I101 | 隧道 I：TCP 上的链路、注册和隧道 | I99, I100 | done |
| I102 | 隧道 II：TLS 链路；pin；保存 hub 的证书 | I101 | done |
| I102b | 隧道 II b：QUIC 链路 | I102 | done |
| I102c | 隧道 II c：WebSocket 链路 | I102b | done |
| I102d | 隧道 II d：hub 的 QUIC 握手限制；监听器的证书文件变化时重新读取 | I102c | done |
| I103 | 隧道 III：hub 的调用和状态、token 过期 | I102c | done |
| I103b | 隧道 III b：控制台套接字和 web 代理 | I103 | done |
| I104 | LLM I：mesh：帧、会话、带信用的流、握手、hello、连接池 | I99, I100 | done |
| I105 | LLM II：node：模型、检查、双向流式转发到上游的调用 | I104 | done |
| I106 | LLM III：hub：node 表、模型、选择和转发 | I105 | done |
| I106b | LLM III b：hub 供页面使用的调用（`/hub/nodes`、`/hub/node/call`、`/hub/node/stream`）、node 列表的字节上限、路由计数（`/mesh/status`） | I106 | done |
| I107 | LLM IV：proxy：agent 的 API、API key、路由、错误 | I106 | done |
| I108 | LLM V：node 的管理：硬件、GPU、固定动作和作业 | I105 | done |
| I109 | 角色的页面：其控制台和方法，写回的编辑；hub 的页面（拆出 I109b、I109c） | I103, I107, I91 | done |
| I109b | 隧道 node 和 proxy 的页面：其状态、hub、服务、转发和 meta | I109 | done |
| I109c | LLM 角色的页面：`/api/me`、其方法（`/api/rpc`）与流（`/api/stream`，Server-Sent Events） | I109, I106b, I108 | done |
| I109d | LLM 角色的页面调用而角色尚缺的方法：`/mesh/*`（dial、undial、kick、listen、limits、tokens）、proxy 的方法（`/proxy/*`：其 API、key、模型、node、profile、统计）；身份的 `http_url` | I109c | done |
| **1.0 之后：WebRTC** | | | |
| I110 | WebRTC I：配置中的 `webrtc`：`webrtc.turn`、`webrtc.media`、`webrtc.proxy`；处理器 `whip`、`whep` 和 `webrtc_proxy` | I79, I100 | done |
| I111 | WebRTC II：基于 akio-turn 的 TURN 服务器，经 UDP、TCP 和 TLS | I110 | done |
| I112 | WebRTC III：基于 akio 钩子的 TURN 服务器：端口范围、带宽、事件、就地修改的限制、排空 | I111, akio A256–A258 | done |
| I113 | WebRTC IV：WHIP 和 WHEP，基于 akio-webrtc `RtcServer` 的 SFU | I110 | done |
| **1.0 之后：流媒体与媒体认证** | | | |
| I120 | 流媒体与媒体认证 I：配置中的 `media_auth` 和 `streaming` | I79 | done |
| I121 | 媒体认证 II：策略、HTTP 请求的检查、`akit media-token` | I120 | done |
| I122 | 流媒体 I：角色的媒体中心及其 RTMP、RTSP 和 SRT 监听器 | I121, I100 | done |
| I123 | 流媒体 II：`httpflv` 和 `hls` | I122 | done |
| I124 | 流媒体 III：`streaming.webrtc`、`stream_whip` 和 `stream_whep` | I123 | done |
| I125 | 媒体页面：`media_pages`、其登录和房间 API | I121、WebRTC 路线的 `whip` 和 `whep` | done |
| I126 | `whip`、`whep` 和 `webrtc_proxy` 上的媒体认证 | I121、WebRTC 路线的处理器 | done |
| I114 | WebRTC V：代理的 WHIP 和 WHEP：`webrtc_proxy` 和 `webrtc.proxy` | I113, I14 | done |
| **1.0 之后：媒体库与频道** | | | |
| I140 | 媒体库 I：决定 043，配置中的 `media_library` | I120 | done |
| I141 | 媒体库 II：目录：扫描、条目、基于 akio-media 的 `mp4` 的探测、文件池、保留的解析后影片；角色 `media_library`；Admin API 的 `/media/library` | I140, I100 | done |
| I142 | 点播：`vod`，由样本表生成的 HLS，按范围提供的文件 | I141, I121 | done |
| I143 | 媒体 token：`media_auth` 的 `keys` 和 `media_tokens`（fit 的 I119） | I121 | done |
| I144 | 会过期的播放 URL：`url_signing`、会话、`media_tokens` 的 `/urls` | I142, I143 | done |
| I145 | 频道：作为直播流播放的媒体库条目，`streaming.channels` | I141, I123 | done |
| I146 | 推送目标：`streaming.push` 和频道的 `push` | I145 | done |
| I147 | 加密分片：`vod` 和频道 HLS 上的 `encrypt` | I144, I145 | done |
| I148 | 视频网站：`media_pages` 的 `libraries`、`vod` 和 `channels`，示例，指南 | I144, I145 | done |
| I149 | 控制台的媒体库页面及其文件管理（fit 的 I138、I139） | I148 | done |
| I150 | BitTorrent I：配置中的 `bittorrent.client` 和 `bittorrent.tracker`，fit 的字段、检查和冲突；后续迭代才运行的内容以"尚不支持"拒绝 | I98 | done |
| I151 | BitTorrent II：基于 akio-bittorrent 的 `TrackerServer` 的 tracker 角色和 `bt_tracker`：HTTP 和 UDP、允许列表、访问控制、上限、统计、其控制台 | I150, I100 | done |
| I152 | BitTorrent III：基于 akio-bittorrent 的 `Client` 的客户端角色：`data_dir` 中的状态、不经校验恢复、原地或以新客户端重载、其 API 和控制台 | I150, I151 | done |
| I153 | BitTorrent IV：通过 URL 和 `watch_dir` 添加、分类、队列、磁盘检查 | I152 | done |
| I154 | BitTorrent V：`alt_speed` 时间表、单个种子的限制、客户端的 `access` 和连接限制（akio A284） | I152 | done |
| I154b | BitTorrent V b：客户端的 `access`、其连接限制、种子的 `max_conns` 和 `upload_slots`，基于 akio 的 A284 | I154 | done |
| I155 | BitTorrent VI：`bt_stream`，边下载边播放文件 | I152 | done |
| I156 | BitTorrent VII：把目录发布为种子，`bt_publish` | I152 | done |
| I157 | BitTorrent VIII：Admin API 的 `/bittorrent/...`、事件、`akit bt`、指标 | I153 | done |
| I158 | BitTorrent IX：客户端和 tracker 的页面 | I157, I109 | done |
| I159 | BitTorrent X：RSS 自动下载、实例共享的 tracker 存储、私有 tracker 的 passkey | I153, I151 | done |
| **1.0 之后：集群管理** | | | |
| I130 | 集群 I：配置中的 `admin.node_id`、`admin.cluster` 和 `admin.cluster_member` | I93c | done |
| I131 | 集群 II：成员需要什么：`GET /node`、保存节点 ID、`GET /schema` | I130 | done |
| I132 | 集群 III：管理端（`akit-cluster`）：存储中的成员和凭据，fit 的文档；轮询器；`/api/m/cluster/nodes`、`/test`、`/state` | I131 | done |
| I133 | 集群 IV：集群页面：概览、节点和节点页面；`docs/guides/cluster.md` | I132 | done |
| I134 | 集群 V：从管理端打开成员自己的页面（`/api/n/<member>/...`） | I133 | done |
| I135 | 集群 VI：分组和对多个成员的操作 | I133 | done |
| I136 | 集群 VII：模板；`/node/managed` | I135 | done |
| I137 | 集群 VIII：带健康门槛的发布 | I136 | done |
| I138 | 集群 IX：漂移和告警；`/config/check` | I137 | done |
| I139 | 集群 X：用户、角色和审计日志 | I137 | done |
| I139b | 集群 XI：NAT 之后主动外连的成员 | I132 | done |
| I139c | 集群 XII：跨成员的指标、日志和证书；`akit cluster` | I138 | done |
| **1.0 之后：AI 助手** | | | |
| I160 | 助手 I：配置中的 `admin.assistant`、存储中的设置和密钥、模块 `ai` | I93c, I91 | done |
| I161 | 助手 II：模型客户端和提供方测试 | I160, I107 | done |
| I162 | 助手 III：对话和读取工具 | I161 | done |
| I162b | 助手 III b：基于 akit 自身日志环的 `log_tail`、`access_log_sample`、`adapt_convert` | I162 | done |
| I163 | 助手 IV：提案、级别和审计日志 | I162 | done |
| I164 | 助手 V：技能 | I162 | done |
| I165 | 助手 VI：问 AI、迁移和审查 | I163, I164, I74 | done |
| I166 | 助手 VII：MCP 服务器 | I163, I164 | done |
| I167 | 助手 VIII：在页面上编辑 | I163 | done |
| I168 | 助手 IX：媒体库的工具和技能 | I163, I164, I149 | done |
| I169 | 助手 X：跨集群（fit 的 I153） | I163, I164, I139；其中三个工具需要 I139c | done |
| **1.0 之后：数据同步** | | | |
| I170 | 数据同步 I：记录、流水线和检查点（fit 的 I163） | — | done |
| I171 | 数据同步 II：内置转换（fit 的 I164） | I170 | done |
| I172 | 数据同步 III：同步的 WASM 插件（fit 的 I165，以及 I165b 中除基准外的部分） | I170、I171 | done |
| I172b | 数据同步 III b：WASM 转换的基准（fit 的 I165b 的基准） | I172 | done（测试框架） |
| I173 | 数据同步 IV：文件作为源和目标（fit 的 I166） | I170、I172 | done |
| I174 | 数据同步 V：批处理作业，如 DataX 那样运行（fit 的 I167） | I170 | done |
| I175 | 数据同步 VI：Elasticsearch 和 OpenSearch 作为目标（fit 的 I168） | I170、I174 | done |
| I176 | 数据同步 VII：Elasticsearch 和 OpenSearch 作为源（fit 的 I169） | I174、I175 | done |
| I177 | 数据同步 VIII：ClickHouse 作为目标和源（fit 的 I170） | I174、I175 | done |
| I178 | 数据同步 IX：HTTP 作为源和目标（fit 的 I171） | I170、I174 | done |
| I194 | 数据同步：S3 及兼容存储作为源和目标（fit 的 I187） | I174、I177 | done |
| I188 | 数据同步：MongoDB 客户端，BSON 与 OP_MSG（fit 的 I181） | I170 | done |
| I189 | 数据同步：MongoDB 作为源（fit 的 I182） | I188、I174 | done |
| I190、I190b | 数据同步：MongoDB 作为目标；一套 MongoDB 连接参数（fit 的 I183、I183b） | I188、I189 | done |
| I206 | 数据同步：SQL Server 客户端，TDS、认证与查询（fit 的 I215） | I170 | done |
| I206b | 数据同步：SQL Server 的 Windows 与 Entra ID 认证（fit 的 I215 的其余部分） | I206 | done |
| I207 | 数据同步：SQL Server 作为源（fit 的 I216） | I206、I174 | done |
| I208 | 数据同步：SQL Server 作为目标（fit 的 I217） | I206、I207 | done |
| I209 | 数据同步：Doris 和 StarRocks 作为目标和源（fit 的 I218） | I174、I177 | done |
| I210 | 数据同步：Loki 和 OpenTelemetry 日志作为目标（fit 的 I219） | I174、I178 | done |
| I211 | 数据同步：InfluxDB 和 TDengine 作为目标（fit 的 I220） | I174、I178 | done |
| I179 | 数据同步：MySQL 客户端：连接、认证与查询（fit 的 I172） | I170 | done |
| I180 | 数据同步：MySQL binlog：事件和值（fit 的 I173） | I179 | done |
| I181 | 数据同步：MySQL 和 MariaDB 作为源（fit 的 I174） | I179、I180、I174 | done |
| I182 | 数据同步：MySQL 快照及其向 binlog 的交接（fit 的 I175） | I181 | done |
| I183 | 数据同步：MySQL 和 TiDB 作为目标（fit 的 I176） | I179、I174 | done |
| I184 | 数据同步：PostgreSQL 客户端（fit 的 I177） | I170 | done |
| I185 | 数据同步：PostgreSQL 作为源（fit 的 I178） | I184 | done |
| I186 | 数据同步：PostgreSQL 快照（fit 的 I179） | I185 | done |
| I187 | 数据同步：PostgreSQL 作为目标（fit 的 I180） | I184、I174 | done |
| I191 | 数据同步：Kafka 客户端（fit 的 I184） | I170 | done |
| I192 | 数据同步：Kafka 作为源和目标（fit 的 I185） | I191、I174 | done |
| I192b | 数据同步：Kafka 的变更事件编解码器；经 TiCDC 的 TiDB（fit 的 I185 其余部分） | I192、I179 | done |
| I193 | 数据同步：Redis 作为源和目标（fit 的 I186） | I170、I174 | done |
| I195、I195b | 数据同步：Admin API 和 `akit sync`；连接测试（fit 的 I188、I188b） | I170、I174 | done |
| I196 | 数据同步：指标、日志和死信（fit 的 I189） | I195 | done |
| I197 | 数据同步：控制台的 Sync 页面（fit 的 I190） | I195、I196 | done |
| I198 | 数据同步：写入事务型目标的恰好一次（fit 的 I191） | I183、I187、I208 | done |
| I199 | 数据同步：互操作和恢复矩阵（fit 的 I192） | 各连接器 | done |
| I200 | 数据同步：基准的测试框架，运行由维护者进行（fit 的 I193） | I199 | done（测试框架） |
| I201 | 数据同步：Sync 的文档和示例（fit 的 I194） | I199 | done |
| I202 | 数据同步：RabbitMQ 作为源和目标（fit 的 I211） | I170 | done |
| I203 | 数据同步：NATS JetStream 作为源和目标（fit 的 I212） | I170 | done |
| I204 | 数据同步：Apache Pulsar 作为源和目标（fit 的 I213） | I174、I191 | done |
| I205 | 数据同步：MQTT 作为源和目标（fit 的 I214） | I170、I174 | done |
| I212 | 数据同步：向量数据库作为目标：Milvus 和 Qdrant（fit 的 I221） | I174、I178 | done |
| I213 | 数据同步：矩阵的第二轮和文档（fit 的 I222） | I199、I202-I212 | done |
| **1.0 之后：跟进 fit 的控制台** | | | |
| I214 | 控制台更新到 fit 352b70dc：重新设计、保存前审核、`page_fill`、常用设置在前、`built`（fit 的 I243、I245、I246 和工作台的重新设计） | I91、I167 | done |
| I215 | 模块的代码只随模块链接（fit 的 I244） | I70 | done |
| **1.0 之后：WebDAV** | | | |
| I216 | WebDAV：`webdav` 处理器（fit 的 I237） | I12、akio A333 | done |
| I217 | WebDAV：锁的持有者、`user_dirs`、`read_only_users` 与 `write_users`（fit 的 I238） | I216、I42 | done |
| I218 | WebDAV：Admin API、指标与控制台的 WebDAV 页面（fit 的 I239） | I217、I214 | done |
| I219 | WebDAV：数据面测试、CI 中的真实客户端、指南（fit 的 I240） | I218 | done |
| I220 | WebDAV：经 Redis 在实例间共享锁，`shared_locks`（fit 的 I241） | I219 | done |
| I221 | WebDAV：以只读方式提供媒体库，`library`（fit 的 I242） | I219、I142 | done |

状态：`todo`、`doing` 或 `done`。下一个可用的迭代编号是 I127（为日志路线和访问控制列表路线预留的 I84 和 I88 未使用；I95 和 I96 为控制台路线预留；I97 改名了 fit 的对外名字；I98–I109、I102b、I102c、I102d、I103b、I109b、I109c 和 I109d 是隧道与 LLM 路线；I110–I114 是 WebRTC 路线，I115–I119 为它预留；I120–I126 是流媒体与媒体认证路线）。
## 基准与优化状态

[规则 24](rules.zh-CN.md) 要求做基准的每项功能（热路径：同轮 A/B；热路径之外的数据面：crate 的微基准）在这里都有一行；
控制面（配置读取、CLI、Admin API、证书、provider）没有。**已测**指 akit 在这项上的数据已测出并入库；**已优化**指做过
针对其开销的工作并有测量，所以只出现在基线里算“已测”，不算“已优化”。两列不都是“是”的行，都是留给压测任务的待办项
（[规则 30](rules.zh-CN.md)）。功能任务把它所在迭代的行加为“否”，并写明应当测什么；压测任务用日期、commit 和结果
更新这一行。

| 功能 | 迭代 | 已测 | 已优化 | 依据或剩余工作 |
| --- | --- | --- | --- | --- |
| 每个请求读取运行时图 | I04 | 是（2026-11-24，`c9d490a`，`crates/akit-runtime/benches/graph_read.rs`，数据见 [进度](progress.zh-CN.md)） | 部分 | 每线程缓存的读取方式是与 `Arc` 克隆和互斥锁对比测量后选定的（1 线程 4.06 ns，16 线程 8.78 ns）；此后没有剖析或调优。 |
| 监听器与 `respond`，HTTP/1.1 和 h2c；空闲连接 | I05 | 是（2026-11-25，`9d9321e`，`bench/results/m1-2026-11-25-akio-fixes`；首次 2026-11-24，`bench/results/baseline-2026-11-24`） | 否 | M1 报告（I25）：fixed 在 HTTP/1.1、HTTPS/1.1、h2c 和 h2 上都排第一；空闲 HTTP/1.1 在 1 万时 1,144 字节、10 万时 1,132（fit 1,497 和 1,441，nginx 556 和 530）。剩余：两者的剖析；h2c 上的 fixed 比 M0 基线低 7–8%（`7c835ad` 对 `9d9321e` 的同轮 A/B）；空闲 HTTP/1.1 对照 nginx；h2c 空闲连接。 |
| TLS 入口（TLS 上的 HTTP/1.1 和 h2） | I09 | 是（2026-11-25，`9d9321e` 带 akio A172，`bench/results/m1-2026-11-25-akio-fixes`） | 否 | M1 报告：fixed 和 static 在 HTTPS/1.1 和 h2 上排第一；空闲 TLS 在 1 万时 12,942 字节、10 万时 12,872（fit 9,879 和 8,593，nginx 29,924 和 29,583）。按锁定的 akio（`dad77a7a`），harness 的 wrk 每次握手都失败（A172）。剩余：每秒握手数对比 fit 和 nginx；空闲 TLS 内存对照 fit。 |
| HTTP/3 入口 | I10 | 否 | 否（尚未实现） | h3 上的 fixed，对比 fit 和 Caddy。 |
| 路由 v1：按主机和路径查找 | I11 | 否 | 否（已实现，未测） | 查找的微基准（不分配内存），以及路由较多时 fixed 对比 I05 线性扫描的同轮 A/B。 |
| 静态文件 | I12、I13 | 是（2026-11-25，`9d9321e`，`bench/results/m1-2026-11-25-akio-fixes`） | 否 | M1 报告：在 HTTP/1.1、HTTPS/1.1 和 h2 上排第一（nginx 的 1.2 到 3.8 倍），h2c 上为 fit 的 98%。剩余：预压缩文件和大文件的 `sendfile`；akio ADR-124 之后的缓存命中（双环缓存、文件很多时 `max_cache_bytes` 的淘汰）；带 `compress` 的大文件（在 akio 文件池上读取并编码）与 fit 对比。 |
| 上游连接池 | I14 | 是（2026-11-25，通过 proxy 场景，`bench/results/m1-2026-11-25-akio-fixes`） | 否 | M1 报告：连接被复用，HTTP/1.1 上 256 个客户端约用 220 个后端连接。剩余：连接数受限时等待连接。 |
| 反向代理：HTTP/1.1、流式请求体、h2 和 h2c 上游 | I15–I18 | 是（2026-11-25，`9d9321e` 带 akio A171，`bench/results/m1-2026-11-25-akio-fixes`） | 否 | M1 报告：排在 fit 和 nginx 之后第三，HTTP/1.1 上每秒 24.5 万请求、HTTPS/1.1 23 万、h2c 23.8 万、h2 22.1 万（最佳的 86–93%），每请求 CPU 27.5 µs，nginx 18.2，HTTP/1.1 上 p99 3.16 ms，fit 2.20；按锁定的 akio，其内存按路由超时窗口内的请求每个增长约 240 字节（A171）。剩余：剖析每请求开销；双向大请求体，及每个进行中请求占用的内存；带 trailer 的请求（I17 每个请求解析 `Trailer`）；h2c 上游（I18）：与 HTTP/1.1 上游对比每秒请求数和每请求 CPU，许多客户端复用少数连接，以及租用流时的按地址锁（`akit_upstream::h2`）；I17b 每个被代理请求的 `CancelToken` 和 `on_gone`；经 h2c 时（I18b）akio 的每流状态及其响应头与空闲定时器（每个 DATA 帧读一次时钟，每个请求一个定时任务），以及被暂停的下载与有节奏的上传，与 HTTP/1.1 对比。 |
| 负载均衡 v1 和 v2 | I19、I36 | 否 | 否（已实现，未测量） | 每种策略选择的微基准（fit 的 `BenchmarkPick` 和 `BenchmarkPickNew`：九种策略、哈希一个键、查找会话保持 cookie），1 线程和 16 线程；对比单个服务器的 proxy A/B；proxy 场景下 `round_robin` 对比 `p2c`、`header_hash` 和 `sticky_cookie` 的同轮 A/B（每个请求的键哈希，以及首个请求复制的 `Set-Cookie`）。 |
| 被动健康检查 | I20 | 否 | 否（已实现，未测） | 请求路径上记录结果的微基准。 |
| 主动健康检查 | I35 | 否 | 否（已实现，未测） | 不在热路径上（选择地址仍只读每个地址一个原子量）：繁忙引擎上探测的开销，每秒探测数千个地址（http 和 tcp），连同探测定时器的线程（akio A45 之前的临时方案）；proxy 场景下开关健康检查的同轮 A/B。 |
| 访问日志 | I21 | 否 | 否（已实现，未测） | fixed 和 proxy 开关日志的同轮 A/B（json，以及 text 或 line），写文件和写 `/dev/null`；默认 4 MiB 缓冲、磁盘慢时满负载下丢弃的行数；每个请求的开销（装箱的响应过滤器、分片锁、格式化）。 |
| 日志文件：写入端、切割、保留、压缩 | I81 | 否 | 否（已实现，未测） | fixed 和 proxy 场景下，访问日志写到带 `rotate`（`max_bytes` 1 MiB，使其频繁切割；`compress` 开和关）的文件，与写不带 `rotate` 的同一文件、与 I81 之前的 main 做同轮 A/B：访问日志的写线程把每次刷出的缓冲原样交给写入端的队列（不复制），由写入端的线程写盘；磁盘慢时满负载下丢弃的行（日志 4 MiB 缓冲之后是写入端 1 MiB 的队列）；负载下一次切割的开销（一次改名、一次打开、为保留策略列一次目录）以及压缩线程上 gzip 的开销（每 MiB 的 CPU，大量切割时 16 个的队列）。 |
| 每次握手选择证书（读取运行时图的 resolver） | I30 | 否 | 否（已实现，未测） | 一个和十个证书时每秒完整 TLS 握手数，对比 I09 的 `sni_cert` 和 fit。 |
| 明文监听器上的 HTTP-01 检查 | I31 | 否 | 否（已实现，未测） | HTTP/1.1 和 h2c 上的 fixed，与 I31 之前的 main 做同轮 A/B（`akit run` 下每个请求一次前缀比较）。 |
| 带 TLS-ALPN-01 和 OCSP 装订的证书选择 | I32 | 否 | 否（已实现，未测） | 与 I31 对比每秒完整 TLS 握手数，有和没有装订的响应（读取 ALPN 列表，带响应者的文件证书还要读第二个 `Published` 映射）；带响应时握手的大小。 |
| Prometheus 指标 | I37 | 否 | 否（已实现，未测量） | fixed 和 proxy 场景下开关 `metrics` 的同轮 A/B（inline 路由的代价是一次线程局部读和三次原子加；代理的路由在 akio A29 之前还多一个装箱的应答过滤器），以及同时开启访问日志（两者共用一个钩子）；大量路由、64 个线程时的一次抓取（按线程的分片）。 |
| OpenTelemetry | I64 | 否 | 否（已实现，未测量） | fixed 和 proxy 场景下 `telemetry.traces` 关闭、开启且 `sample_ratio` 为 0（每个请求一次字段查找）、开启且为 1（每个请求：生成 id、设置 `traceparent` local、把 span 编码进线程自己的缓冲区、一次分片锁）的同轮 A/B；默认 4 MiB 队列、collector 很慢时满负载下丢弃的 span；导出线程的开销；`Tracer::sample` 和 `Tracer::end` 的微基准（fit 的 `BenchmarkSample`、`BenchmarkEnd`）。 |
| 静态 musl 发布二进制 | I65 | 否 | 否（已实现，未测量） | 用发布的静态 musl 二进制（`scripts/dist.sh`，musl 的分配器）与同一提交的 glibc 构建做 fixed 和 proxy 场景的同轮 A/B、轮次交替：多线程下 musl 的分配器是否损失吞吐量或内存，从而决定全局分配器是否值得引入一个依赖（[决策 009](decisions/009-packaging.zh-CN.md)）。 |
| M4 退出：里程碑结束时的完整测试框架；空闲的 provider | I66 | 否 | 否 | M4 没有改动请求路径。留给基准测试任务（规则 24 的里程碑结束）：用 M4 的构建与 fit、nginx、Caddy 和 Traefik 跑完整测试框架，按 [M4 报告](../bench/results/m4-report-2026-11-25.zh-CN.md) 的方式排名；对正在服务、带一个监视中但空闲的 Kubernetes 或 Docker provider 的 akit 与不带 provider 的同一配置做同轮 A/B、轮次交替，以及 provider 每秒应用一个新版本时请求的 p99。 |
| engine 预算与只统计客户端的连接上限 | I79b | 部分（2026-11-26，akio `76a010c1`：akio 的同轮 A/B，见 akio 的 docs/BENCHMARKS“引擎排队字节预算与已接受连接上限”：HTTP/1.1、pipelined、h2c 与 TCP echo 在 epoll 和 io_uring 上、两项设置关闭与开启时都与 akio 的 main 相差 1% 以内） | 否（已实现，akit 中未测） | akio 一侧已测。akit 中留待测量：fixed 与 proxy 场景在默认 `max_pending_bytes`（内存的一半：监视线程，每次读一次 relaxed load）与去掉预算的同一构建（akio 的 `Live::set_max_pending_bytes(None)`）之间对比，HTTP/1.1 和 h2c；大量慢客户端（10,000 个不读 1 MiB 响应的客户端）下与 fit 对比：akit 的 RSS 是否受预算约束、预算生效期间其他客户端的延迟，以及恢复的速度。 |
| 匹配器 v2 与表达式 | I39 | 否 | 否（已实现，未测） | 带匹配器、表达式和路径正则的 `find_request` 微基准（不分配内存，`tests/no_alloc.rs`）；fixed 场景下对比 I39 基线的同轮 A/B（一条路由、没有匹配器：预期在噪声以内）。 |
| 重写、跳转与头处理 | I40 | 部分（2026-11-25，`2a1422d`，[M3 报告](../bench/results/m3-report-2026-11-25.zh-CN.md)：`rewrite` 每请求 +0.4、`headers` +0.5 µs（epoll；fit 为 +0.3、+1.0）；`redirect` 每秒 815k（fit 765k）） | 否（已实现，未测） | 在 proxy 场景上做同轮 A/B：带 `headers`（请求和响应修改）与 `rewrite` 的路由对比不带它们的同一路由；每个请求上响应过滤器（一个装箱闭包和一次 `Arc` 克隆）的开销，以及把请求字段放在上下文 local 中的开销（在 akio API 需求 A33 之前的临时方案）。 |
| 限流、并发与大小限制 | I41 | 部分（2026-11-25，`2a1422d`，[M3 报告](../bench/results/m3-report-2026-11-25.zh-CN.md)：`rate_limit` +0.2、`concurrency_limit` +0.4、`body_limit` -0.1 µs（epoll；fit 为 +0.4、+0.4、+0.3），单个键，256 个连接） | 否（已实现，未测） | 在 proxy 场景上做同轮 A/B：每种限制设得足够高、从不拒绝的路由对比不带它的同一路由：按 ip 和按头的 `rate_limit`（一把分片锁、一次 SipHash、一次 map 查找），1、1000 和 1000000 个客户端键、64 个线程（分片的争用），与 fit 的 `BenchmarkRate` 一样；`concurrency_limit`（同一共享缓存行上的两次原子操作，以及在 akio A48 之前的一个装箱响应过滤器和一次 `Arc` 克隆）；`body_limit`（每个请求只查一次字段）。 |
| Basic 认证与客户端证书 | I42 | 部分（2026-11-25，`2a1422d`，[M3 报告](../bench/results/m3-report-2026-11-25.zh-CN.md)：记住密码后的 `basic_auth` +0.7 µs、无证书的 `client_cert` +0.0（epoll；fit 为 +0.6、+0.4），HTTP/1.1） | 否（已实现，未测） | 在 proxy 场景上做同轮 A/B：带 `basic_auth` 的路由（已记住的密码：一次 base64 解码、一次 HMAC-SHA-256，以及在 akio A33 之前把请求字段改写进上下文本地值）和带 `client_cert` 与 `subject_header` 的路由（主题按线程缓存），对比不带它们的同一路由，覆盖 HTTP/1.1、h2 和 h3；密码的首次校验（一次挂起，到 akio 线程池再回来）在每秒几百个新用户时的开销，以及大量错误密码对已记住用户延迟的影响。 |
| 转发认证 | I43 | 部分（2026-11-25，`2a1422d`，[M3 报告](../bench/results/m3-report-2026-11-25.zh-CN.md)：epoll 上每请求 +20.4 µs，fit 为 +17.0，每秒请求数为 fit 的 97%，鉴权服务很快（nginx）） | 否（已实现，未测） | 在 proxy 场景上做同轮 A/B：带 `forward_auth`、认证服务在本机且很快的路由，对比不带它的同一路由，覆盖 HTTP/1.1 和 h2：检查的开销（构造认证请求的字段、一次挂起、认证 upstream 的连接池上的一次交换、在应答所在的 I/O 线程上恢复）；成千上万个请求等待慢认证服务时的延迟和内存，以及此时快路由的延迟。 |
| JWT 与 JWKS | I44 | 部分（2026-11-25，`2a1422d`，[M3 报告](../bench/results/m3-report-2026-11-25.zh-CN.md)：HS256、令牌已验证并缓存：epoll 上每请求 +1.9 µs，io_uring +2.4，fit 为 +1.1） | 否（已实现，未测） | proxy 场景上带 `jwt` 的路由与不带它的路由的同轮 A/B，经 HTTP/1.1 和 h2，按算法（HS256、EdDSA、ES256、RS256），令牌已在缓存中（一次 SHA-256 和一次每线程 map 查找，claims 字段在 akio A33 之前改写进上下文局部变量）和重新校验（大量不同令牌：在 I/O 线程上校验签名），同 fit 的 `BenchmarkJWT`；等待 JWK 集获取的请求的延迟，以及期间其他路由的延迟。 |
| 重试、熔断、按路由超时 | I45 | 部分（2026-11-25，`2a1422d`，[M3 报告](../bench/results/m3-report-2026-11-25.zh-CN.md)：`circuit_breaker`、上游健康：epoll 上每请求 +0.7 µs，fit 为 +1.1） | 否（已实现，未测量） | 在 proxy 场景上对带 `retry` 和带 `circuit_breaker` 的路由与不带它们的同一路由做同轮 A/B，上游健康：每个请求读取预算的开销（向满的预算存入不写内存），为重放保留的模板（复制出站字段和最多 64 KiB 的 body，一个装箱的 `Again`），熔断器装箱的响应过滤器及其在共享步计数上的两次原子加，64 个线程（计数的争用）；以及上游一半请求失败时：相对预算的每秒重试数，和熔断器的打开路径。 |
| 加权上游、镜像、故障转移 | I46 | 否 | 否（已实现，未测量） | 在 proxy 场景上对带 `upstreams`（两个，按权重）和带 `failover` 的路由与带 `upstream` 的路由做同轮 A/B：每个请求按权重抽取和读取 `available` 的开销；`mirror` 为 100% 时，对快的镜像（复制字段和消息体，每个请求多一次交换）和对不回应的镜像（保持 256 的上限：请求的延迟和 akit 的内存），覆盖 HTTP/1.1 和 h2。 |
| 中间件（其余） | I48 | 是（2026-11-25，`2a1422d`，[M3 报告](../bench/results/m3-report-2026-11-25.zh-CN.md)，`bench/modules.sh`） | 否 | 每个中间件在 HTTP/1.1 的 proxy 场景上与 fit 对比，akit 分别在 epoll 和 io_uring 上，二者运行同一份配置：每个中间件增加的开销与 fit 相差不到 1 µs，只有 gzip（+6.7 µs，fit +3.9）、`wasm`（+13.6，fit +6.4）和 `forward_auth`（+20.4，fit +17.0）例外。剩下：h2 和 h3 上的同样测量，以及对落后的两项做剖析。 |
| 压缩 | I47 | 部分（2026-11-25，`8413090`，[M3 报告](../bench/results/m3-report-2026-11-25.zh-CN.md)：以 fit 的默认级别 gzip 1 KiB JSON：每请求 +6.7 µs，fit 为 +3.9；不压缩的响应 +0.8，fit 为 +1.2；仅 HTTP/1.1） | 否（已实现，未测量） | 按 I47 的要求，每种编码对比 fit：代理场景前面加 `compress`，完整的 JSON 消息体和服务端推送事件流，走 HTTP/1.1 和 h2，每种编码用 fit 的默认级别（每秒响应数、服务端 CPU、线上字节数）；过滤器对它不压缩的响应（图片）的开销，与不加中间件对比；同时保持的压缩流（1000 个）的内存；静态处理器的副本与 fit 的对比（内存中文件的 `compress`）。 |
| 重写与重定向的正则 | I48 | 否 | 否（已实现，未测量） | 对比 fit：代理场景前面加带 `regexp` 与 `replacement` 的 `rewrite`（匹配与不匹配）和 `to` 中带分组的 `redirect`，每秒请求数和每请求分配次数，与不加中间件对比；akio-regex 的 `captures` 与 `replace_all` 在路径长度文本上对比 Go 的 `regexp`。 |
| WebSocket 与 gRPC 代理 | I49、I50 | 部分（2026-11-25，1 万个空闲 WebSocket，`bench/results/m1-2026-11-25-akio-fixes`：每个 4,452 字节，fit 5,916，nginx 22,275） | 否（I49 与 I50 已实现） | 对比 fit：经 akit 的 WebSocket 每秒消息数（小消息回显）与每秒字节数（大消息），来自 HTTP/1.1、h2 和 h3 客户端；每个打开的 WebSocket 的内存（空闲时，以及每个方向各有 64 KiB 待发时）；每秒握手数（生成密钥、上游连接离开连接池）；I50：对比 fit，每秒 gRPC 调用数（一元调用，h2c 与 h2 上游）与一个流上每个方向的每秒消息数。 |
| TCP 和 UDP 代理、SNI 路由、单端口多协议 | I51–I53 | 否 | 否（I51–I53 已实现，未测） | 按 I51 的要求对比 fit 和 nginx 的 `stream`：TCP 吞吐（fit 的 `BenchmarkTCPProxy`，每次回显 256 KB，直连与经 akit 对比）、每秒连接数、每个空闲连接的内存；UDP 每秒数据报数与同时的会话数；10,000 个连接时每个服务在 akit 定时线程上的空闲扫描（akio A78 之前的权宜之计）；共享端口上协议嗅探的开销（I53）。I52：按 SNI 分流的监听器（拨号前读取并解析 ClientHello）与不分流的监听器每秒连接数的对比，以及接受时读 PROXY 头、向上游发送 PROXY 头时的情形；带与不带 `proxy_protocol` 的监听器上 HTTP/1.1 与 h2c 的请求速率，以及不带时 akio ADR-118 的开销（每个请求一次 `OnceLock::get`）。 |
| eBPF sockmap 中转 | I51b | 否 | 否（I51b 已实现，未测） | 在基准主机上以 root（Linux 6.15+）运行，对比不带 `sockmap` 的同一监听器以及 fit：TCP 吞吐（fit 的 `BenchmarkTCPProxy`，每次回显 256 KB）和每 GB 的 CPU，每秒连接数（每个连接拼接的开销：两次 `TCP_INFO` 读取、映射表的两次插入和闸门），以及小回显的延迟；10,000 个已拼接连接时 akit 定时线程上的空闲扫描（每次扫描每个套接字三次系统调用），以及大量连接同时关闭时排空的轮询。 |
| LLM 角色：hub、node、proxy | I105–I107 | 否 | 否（已实现，未测） | 对比 fit 的角色（fit 对 fit、akit 对 akit、以及混合），以 OpenAI 兼容的桩作上游：经 proxy → hub → node → 上游每秒的调用数，小正文和 3 MiB 正文（超过 1 MiB 时流式传输）；流式回答的首字节与各事件的延迟；256 个调用同时进行；hub 每转发一个调用的 CPU；每个角色上每个进行中调用的内存；一个慢 agent 只压住自己的调用。 |
| LLM mesh | I104 | 否 | 否（已实现，未测） | 对比 fit 的 mesh（fit 对 fit、akit 对 akit、以及混合）：一条链路上和一组链路上每秒的调用数；一条链路上 256 KiB 窗口下单个流每秒的字节数，以及 64 个流同时；一个慢读者只压住自己的流而链路上其他流照常进行（窗口，以及链路的 64 KiB 高水位及其暂停的读取）；1 KiB 以上帧的 gzip 每帧 CPU；每条空闲链路和每个流的内存。 |
| 隧道：hub、node、proxy | I101–I103（I102b、I102c、I103b） | 否 | 否（已实现，未测） | 对比 fit 的隧道（fit 的 hub 配 fit 的 node 和 proxy、akit 的三者、以及混合）：一条隧道、以及一条链路上 64 条隧道同时的每秒字节数，明文、`body_password` 密封以及经 TLS（I102）、QUIC（I102b：流的发送缓冲和 wire 的溢出队列，合起来是 `LINK_QUEUE`）和 WebSocket（I102c）；每秒打开的隧道数（proxy 的 accept、经 hub 的 `tunnel/open`、node 的拨号）；hub 转发每 GB 的 CPU；每条空闲隧道和每条链路的内存；一个慢服务压住一条隧道而链路上其他隧道照常进行（只由窗口调节链路，其队列上限为 fit 的 `LinkQueue`，A234）；I103b：经 web 代理和 hub 控制台套接字的每秒字节数（双向密封，每条消息 64 KiB），对比 fit，以及 hub 每 GB 的 CPU。 |
| WebRTC：TURN、WHIP 和 WHEP、代理 | I111–I114 | 否 | 否（尚未实现） | 与 fit 的角色对比（fit 的 TURN 服务器和媒体服务器对比 akit 的，使用相同的客户端）：经一个 allocation 和同时 1,000 个 allocation 中继的 TURN 数据报数和每秒字节数，经 channel 和经 indication，基于 UDP、TCP 和 TLS，并列 coturn；每秒建立的 allocation（校验凭据、绑定中继）；每 GB 中继的 CPU 和每个空闲 allocation 的内存。WHIP 和 WHEP：一个发布者 4 Mb/s 的视频转发给 1、100 和 256 个观看者（每个观看者的 CPU、转发延迟、丢弃的包），每秒应答的 PeerConnection，每个会话的内存；一个慢观看者不拖住其他人。代理：经其端口每秒中继的数据报，每秒应答的会话，每个中继的内存。 |
| 流媒体角色与媒体认证 | I121–I124 | 否 | 否（已实现，未测） | 对比 fit 的角色以及 SRS 或 MediaMTX：一路通过 RTMP 推送的流（ffmpeg `-re`，H.264 和 AAC，4 Mbit/s）由 1、100 和 1,000 个播放器通过 RTMP、HTTP-FLV、HLS（fMP4 和 MPEG-TS）、RTSP 和 SRT 播放：CPU、每个播放器的内存、出口吞吐、为慢播放器丢弃的包、首帧时间；每秒推流和播放数（握手和认证检查）；每次推流和每个 HLS 分片的一次 `media_auth` 检查，分别用静态 token、签名 token 和已记住的 bcrypt 用户。 |
| 媒体库：点播与频道 | I141、I142、I145、I147 | 否 | 否（尚未实现） | 对比 fit 的 `vod` 和提供预先切好的相同分片的 nginx（fit 的 I133：各占 CPU 0–3，wrk 在 8–15，合成的媒体库）：fMP4 和 MPEG-TS 每秒分片数和 RSS，分别来自缓存和由解析后的影片构建；无缓存时条目首个分片的时间（读取并解析 `moov`、规划、构建分片）；扫描 10,000 个文件的时间和内存；每小时影片的解析后影片内存；开启 `url_signing` 时每个请求一次检查；开启 `encrypt` 时每个分片的 AES-128 开销；频道：每个频道和每个观看者的 CPU。 |
| 正向代理：SOCKS 与 HTTP CONNECT | I55 | 否 | 否（已实现，未测） | 对比 fit（原始吞吐另对比 nginx 的 `stream`）：经 SOCKS5 隧道和 HTTP/1.1 CONNECT 隧道的每秒字节数（每次回显 256 KB，同 fit 的 `BenchmarkTCPProxy`），每秒建立的隧道数（握手、规则检查、在线程池上解析名字以及 `connected` 检查），每个空闲隧道的内存；共享端口上 SOCKS 的开销（akio-mux 的问候规则与 HTTP、TLS 并列）对比只有 HTTP；10,000 条隧道时 akio-socks 看门狗线程的开销（ADR-119 在其上增加了连接超时）。 |
| 响应缓存 | I67、I68、I69 | 部分（2026-11-25，I76，`346ad8b`：基准框架的 `cache-hot` 和 `cache-zipf` 对照 nginx 和 fit，以及 1,000 个客户端的击穿，见 [M5 报告](../bench/results/m5-report-2026-11-25.zh-CN.md)） | 否 | I76 已测：经基准框架的内存命中（4 KiB；akit 第一，HTTP/1.1 上是 nginx 的 1.5 倍、h2c 上 6.2 倍，100,000 个路径时 1.75 倍，领先 fit 12% 到 23%），以及 1,000 个客户端请求一个冷键时只取一次源站。剩下的，对比 fit，按 I67 的实现：内存命中（4 KiB 与 1 MiB 消息体，HTTP/1.1 与 h2），经代理保存的未命中（旁路复制的流式消息体）对比仅代理，缓存直接放行的请求（POST、`no-store` 响应）对比无中间件的开销，大量键与单个热点键下分片锁的表现。I68：从磁盘读回的命中（64 KiB 与 1 MiB，大量并发下磁盘线程池的线程与队列），未命中率高到填满 `MAX_PENDING_WRITES` 时的磁盘写入，大量客户端对同一个键的惊群，开启锁与 `disable_lock` 两种情况（等待者的挂起与恢复、每次获取一个定时器），以及 stale-while-revalidate 的后台获取。akio ADR-116 的旁路：有旁路的流对比无旁路的流。I69：带标签响应（0 与 32 个标签）对比无标签响应的保存开销，以及服务期间对大 zone 按前缀和按标签清除（分片锁与磁盘索引锁的持有时间）。 |
| FastCGI | I75 | 否 | 否（已实现，未测量） | 对比 fit 和 nginx 的 `fastcgi_pass`，经 TCP 和 Unix 域套接字连接 PHP-FPM（或立即应答的 FastCGI 应用）：小页面的每秒请求数与延迟，HTTP/1.1 与 h2；1 MiB 上传与 16 MiB 下载（每个进行中请求的内存，双向 64 KiB 水位线）；连接复用对比每个请求一个连接；客户端多于 `max_conns` 时连接池的队列；`try_files` 的开销（每个候选在 akio 逻辑线程池上一次 `stat`）对比不带它的路由；每秒大量请求时，handler 每 100 ms 在 akit 定时器线程（A45 的临时方案）上对其交换的巡检。 |
| WASM 插件 | I71、I72 | 部分（2026-11-25，I76，`346ad8b`：fit 的 `headers` 插件在 akit 和 fit 中，HTTP/1.1 和 h2c，见 [M5 报告](../bench/results/m5-report-2026-11-25.zh-CN.md)） | 否 | I76 已测（`bench/run.sh -servers akit-wasm,fit-wasm -scenarios fixed,wasm`）：fit 的 `headers` 插件在 HTTP/1.1 上让 akit 每个请求多花 14.7 µs CPU，fit 6.8 µs（akio-wasm 解释执行，wazero 编译执行：akio API 请求 A180，akio 的 W5）；h2c 上 2,048 个同时进行的请求超出 1,024 的队列，两者都立即以 503 回答多出的部分。剩下的：对照 fit（wazero 的编译器）和无插件：请求经过 fit 的 `headers` 插件（Go guest）和一个空插件（`fit_on_request` 返回 0），HTTP/1.1 和 h2，每秒请求数和延迟，对比不带该中间件的路由（交给池再交回、复制请求、调用本身）；实例上单独的 guest 调用（akio 的 W5：akio-wasm 的解释器对比 wazero 的解释器和编译器）；客户端多于 `instances` 时的池（队列，超出后 503）；trap 之后重建实例（Go guest 的 `_initialize`）。Proxy-Wasm（I72）：请求经过 Proxy-Wasm Go SDK 的 `http_routing`（配置 `1`，请求不变），对照 fit 和无插件，如 fit 的 `BenchmarkProxyWasm`；响应经过 fit 的 `response` 过滤器（`upper`）和 SDK 的 `http_headers`，头部在池上挂起、响应体在池上过滤，一个完整的 4 KiB 响应体和一个流式的 1 MiB 响应体，HTTP/1.1 和 h2，对照 `response: none` 和无插件。 |
| 有流量时频繁替换配置 | I38 | 否 | 否（已测试，未测量） | fixed 和 proxy 场景，HTTP/1.1 和 h2c，期间每 10 ms 经 SIGHUP 和 Admin API 替换一次配置，对照同一轮中不替换：替换期间的每秒请求数、p99 延迟和错误，以及替换 10 万次后 akit 的 RSS 和描述符数；完整测试套件的 M2 报告（规则 24，里程碑结束）。 |
| 访问控制列表 | I85–I87 | 否 | 否（已实现，未测量） | 同 fit 的 `BenchmarkAllows`：一个策略的查找（一个含 10、10,000 和 1,000,000 个前缀、从文件读入的列表，以及串联的三个列表），IPv4 和 IPv6 地址，1 和 16 个线程，不分配内存。与不带 `access` 的同一配置做同一轮 A/B、交替轮次：带大型拒绝列表时，监听器在 accept 时拒绝或接受的每秒连接数（akio 的过滤器，A3：每次 accept 一次 `Arc` 读取加一次查找）；路由带自己的列表（逐请求检查：一次图读取加一次查找）与不带时，fixed 和 proxy 场景在 HTTP/1.1、h2c 和 h3 上的表现；由 akit-l4 的入口决定的 `tcp` 服务每秒连接数；被拒绝的 `udp` 数据报洪泛（在 akio 的过滤器处丢弃，A220）对正常会话延迟的影响。 |
| 控制台与加密的 store | I89–I93c | 否 | 否（控制面） | 控制台属于控制面（规则 24：自身无需基准），但与数据面共用主机。同一轮 A/B、交替轮次：fixed 和 proxy 场景在控制台遭受大量失败登录（成本 10 的 bcrypt 在其单线程登录池上，16 个等待，其余 503）时和没有时，并有一个已登录客户端每秒轮询 `GET /api/m/admin/status`：数据面的每秒请求数和 p99 不应变化。控制台自身的数字仅作记录：成本 10 和 12 时每秒登录数；工作台首次加载（其 2.5 MB 文件，从内存提供）在 HTTP/1.1 和 TLS 上的耗时。I93：启动时 store 的密钥派生（fit 的 Argon2id 参数 3、64 MiB、4 线程：耗时和峰值内存），以及 4 MiB 配置一次写入（密封、同步、重命名）的延迟。 |
| 集群管理：管理端的轮询器和对成员的调用 | I132–I139c | 否 | 否（控制面） | 控制面（规则 24），但与数据面共用主机。同轮 A/B、交替进行：在每秒轮询 256 个替身成员（`max_concurrency` 8，各读 `/node` 和 `/status`）的管理端上跑 fixed 和 proxy 场景，与不轮询相比；在每秒被轮询的成员上跑，与未被轮询相比：每秒请求数和 p99 不应变化。记录：256 个成员一轮轮询的耗时；50 个成员、每批 10 个、门槛 5 s 的滚动发布从头到尾的耗时；有 256 个成员及其状态时管理端的内存。 |
| 数据同步：流水线的吞吐 | I170、I171、I173、I174、I175、I176、I177、I178、I188-I190b、I194、I195、I196、I204、I205、I206-I208、I209、I210、I211、I212 | 否 | 否（已构建，未测量） | 热路径之外的数据面（规则 24）：`akit-sync` 的微基准。`generate` 流水线写入一个和两个 `memory` 汇以及 `stdout`（写到空写入器）：批大小 1、50 和 500、事务大小 1 和 10 时每秒的记录数和每条记录的 CPU；一条记录的规范 JSON（写和读，每条记录的分配次数）；汇停滞时队列的上限（持有的记录数和字节数，RSS 保持平稳）；检查点的写入（临时文件、fsync、rename、目录 sync）在 `checkpoint_interval` 为 1 ms 与 5 s 时的对比。在同一台主机上对照 fit 的 `BenchmarkPipeline`（`sync/pipeline_bench_test.go`）。I171：每条记录经过转换链的开销（fit 的七个转换串成一条链，处理一条包含各种值类型的 update：每条记录的耗时和分配次数，对照 fit 的 `BenchmarkChain`，`sync/transform_test.go`），以及有链和无链的流水线对比。I173：文件源每秒读的行数，对照 Filebeat（一个文件和一千个文件，100 字节和 1 KiB 的行，`line` 和 `json` 编解码器；每行的 CPU、同时打开的文件数、检查点的大小），以及文件目标每秒写入并 sync 的行数（含轮转），对照 fit 的 `syncfile` 基准（`sync/file/bench_test.go`）。I174：批量复制对照 DataX：一个分块的 `generate` 作业把一百万条记录写入 `memory` 目标（以及之后有了的数据库到数据库），`max_parallel` 为 1、4 和 16 时每秒的记录数和每条记录的 CPU，在同一台主机上对照 fit 的作业和 DataX；分块读取者和并行写入者的扩展性，以及规划 100,000 个分块时检查点的大小。I175：`elasticsearch` 目标每秒写入 Elasticsearch 8 和 OpenSearch 2 的文档数（每批 500 和 5,000 条记录，一个写入者和作业的八个），每个文档的 CPU 和字节数，在同一台主机上对照 fit 的目标；MySQL 到 Elasticsearch，对照 Canal 和 Debezium（与 I181 一起）。I176：`elasticsearch` 源每秒从 Elasticsearch 8 和 OpenSearch 2 读出的文档数（通过时间点读一百万个文档的快照，`page_size` 为 1,000 和 5,000；按游标轮询；作业的切片，`max_parallel` 为 1、4 和 16），每个文档的 CPU 和字节数，在同一台主机上对照 fit 的源；通过作业从 Elasticsearch 到 Elasticsearch，对照 Logstash 的 elasticsearch 输入。I188-I190b：`mongo` 源从 MongoDB 8 副本集每秒读出的变更数（先快照，再变更流），`mongo` 目标每秒写入其中的文档数（每批 500 和 5,000 条记录，一个写入者和作业的八个），每条记录的 CPU，在同一台主机上对照 fit 的连接器。I177：`clickhouse` 目标每秒写入 ClickHouse 25.8 的行数（每批 500 和 5,000 条记录，`deletes` 为 `flag` 和 `delete`，一个写入者和作业的八个），每行的 CPU 和字节数，在同一台主机上对照 fit 的目标；`clickhouse` 源每秒读出的行数（按键集读一千万行的快照，`page_rows` 为 10,000 和 100,000；按游标轮询；作业的分块，`max_parallel` 为 1、4 和 16），对照 fit 的源；MySQL 到 ClickHouse，对照 Canal 和 Debezium（与 I181 一起）。I178：`http` 源经 `sync_ingest`（每个请求 1、100 和 1,000 条 NDJSON 记录，1 和 64 个客户端，在 `basic_auth` 之后）写入 `memory` 目标时每秒的记录数，以及请求从发出到在确认时得到应答的延迟，在同一台主机上对照 fit 的处理器；`http` 目标每秒发往替身端点的记录数（NDJSON 和 JSON 数组，每批 500 和 5,000 条记录，一个写入者和作业的八个），每条记录的 CPU 和字节数，对照 fit 的目标。I194：`s3` 目标每秒写入 MinIO 和 SeaweedFS 的记录数和字节数（每批 500 和 5,000 条记录，开关 gzip，一个写入者和作业的八个），每条记录的 CPU 及其中 SigV4 签名所占的部分，大对象的请求体按连接排空流式发送（RSS 保持平稳），在同一台主机上对照 fit 的目标；`s3` 源每秒从中读出的行数（普通和 gzip 的对象，`range_bytes` 为 1 MiB 和 8 MiB），对照 fit 的源。I210：文件到 Loki，即 fit 的 `files-loki` 场景（I200 的测试框架）：`file` 源写入 `loki` 目标（snappy 压缩的 protobuf 和 JSON；每批 500 和 6,500 条记录），每秒的行数、每行的 CPU 和 RSS，在同一台主机和全新的 Loki 3.5.5 上对照 fit、Promtail 3.5.5 和 Grafana Alloy 1.21.3，按 Loki 的 `loki_distributor_lines_received_total` 计数；以及 `otlp_logs` 目标每秒写入 OpenTelemetry Collector 的日志记录数（protobuf 和 JSON，开关 gzip），对照 fit 的目标。 I212：`qdrant` 目标每秒写入 Qdrant 1.15 的点数和 `milvus` 目标每秒写入 Milvus 2.5 单机版的实体数（4、768 和 1,536 维的向量；每批 500 和 5,000 条记录，一个写入者和作业的八个；upsert 和 delete），每条记录的 CPU 和字节数，在同一台主机上对照 fit 的目标；以及 `embed` 变换针对立即应答和 50 毫秒后应答的替身嵌入 API 每秒处理的记录数（`batch_records` 64 和 512，`max_parallel` 1、4 和 16，文本全为新的和全已缓存），每批的 CPU、分配和线程，`cache_bytes` 处缓存的内存，在同一台主机上对照 fit 的变换。I209：`doris` 目标每秒写入 Doris 2.1 和 StarRocks 3.4 的行数（每批 500 和 5,000 条记录，JSON 和 CSV，经 FE 重定向和直接写 BE），每行的 CPU 和字节数，在同一台主机上对照 fit 的目标；`doris` 源每秒读出的行数（按键集读一千万行的快照，`page_rows` 为 10,000 和 100,000；按游标轮询），对照 fit 的源；MySQL 到 Doris，对照 Flink CDC（与 I181 一起）。I211：`influxdb` 目标每秒写入 InfluxDB 2.7（v2 和 v1 API）和 InfluxDB 3 Core 的点数（每批 500 和 5,000 条记录，开关 gzip，一个写入者和作业的八个），每个点的 CPU 和字节数及其中 gzip 所占的部分，在同一台主机上对照 fit 的目标；`tdengine` 目标以 `schemaless` 和 `sql` 模式每秒写入 TDengine 3.3.6 的行数（同样的批次和写入者），对照 fit 的目标；I205 完成后，MQTT 到 InfluxDB 的端到端。I206-I208：`mssql` 源从 SQL Server 2022 每秒读出的变更数（先快照，再 CDC 和变更跟踪），`mssql` 目标每秒写入其中的行数（`MERGE` 与批量加载，每批 500 和 5,000 条记录，一个写入者和作业的八个），每条记录的 CPU，在同一台主机上对照 fit 的连接器。I195：I195 前后流水线每秒的记录数，其计量器每读一条记录两个原子操作、每次标记移动一次加锁。I196，待测量：每 sink 计数器（每写出一批计数记录数和字节数，I195 的计量器旁的 relaxed 原子量），在一次运行中比较 `307b2d7a` 与 `80f0225a`（I196 之前的提交）处的 akit，每秒记录数和 CPU，用 I200 的测试框架：`bench/sync/run.sh -scenarios files,mysql-kafka -movers akit,akit-base -n 6 -base 80f0225a 307b2d7a`（[bench/sync](../bench/sync/README.zh-CN.md#一次运行中的两个-akit-构建)）。I205：`mqtt` 源每秒从 Mosquitto 2 和 EMQX 5 读到 `memory` 目标的消息数（QoS 0、1 和 2，版本 3.1.1 和 5，`receive_maximum` 128 和 1,024，目标的确认以 PUBACK 和 PUBREC 回送），以及 `mqtt` 目标每秒写入它们的消息数（QoS 1 和 2，`max_inflight` 64 和 1,024，一个写入者和作业的八个），每条消息的 CPU，在同一台主机上对照 fit 的连接器；MQTT 到 InfluxDB 的端到端。I204：`pulsar` 源每秒从 Pulsar 4.0 standalone 读取的消息数（四个分区的分区主题，每个分区一个 reader 和一个持久订阅，每批 1 和 1,000 条消息，LZ4 和 zstd）和 `pulsar` 目标每秒写入的消息数（每批 500 和 5,000 条记录，`dedup` 为 `read_back` 对照 `off`），每条消息的 CPU 和字节数以及生产者启动时回读的开销，在同一台主机上对照 fit 的连接器。 |
| 数据同步：对比 fit 及其替代的工具（fit 的 I193 计划） | I200 | 否 | 否（测试框架已建好，未运行） | fit 的 sync 基准，akit 作为其中一个 mover（[bench/sync](../bench/sync/README.zh-CN.md)）：`bench/sync/run.sh main` 运行 fit 的计划 S1-S10（文件对比 Filebeat，文件到 Loki 对比 Promtail 和 Alloy，MySQL 到 Elasticsearch 和到 Kafka 对比 Canal 和 Debezium，PostgreSQL 和 SQL Server 到 Kafka 对比 Debezium，MySQL 批量复制对比 DataX，RabbitMQ 到 Kafka 对比 Kafka Connect），每项 3 轮，用 fit 的 benchreport 评分，给出 akit 相对 fit 和对手的位置（规则 28）；MQTT 的两项（S8、S10）自 I205 起有 akit。 |
| 数据同步：WASM 转换对照内置转换，按每条记录 | I172、I172b | 否 | 否（测试框架已构建，未运行） | 热路径之外的数据面（规则 24）：`akit-sync` 的微基准，对应 fit 的 `BenchmarkSyncTransform`，由 `bench/sync-transform.sh` 与 fit 的一起运行（[bench](../bench/README.zh-CN.md#wasm-转换的开销)）。改写命名空间的 `wasm` 转换（fit 的测试插件，模式 `route`）对照做同样事的内置 `route`，按每条记录计：耗时和宿主的分配次数，批大小 64 和 256，一个和四个实例，二进制形式和 JSON（fit 在基准主机上：内置 109 ns；Go 的二进制形式在一个/四个实例上 3.38 / 1.15 µs，0.18 到 0.21 次分配；JSON 55.6 / 16.3 µs，209 次分配）。经过 `wasm` 转换的 `generate` 管道对照不经过的，每秒记录数。插件的启动（Go 运行时在 akio-wasm 解释器中）和每个实例的内存。 |
| 助手：模型调用和对话的流 | I160–I169 | 否 | 否（控制面） | 控制面（规则 24），但其模型调用和对话与监听器共用 engine。同轮 A/B、交替进行：在 4 个对话以模型替身所能的最快速度流式输出（其中一个浏览器读得慢）时跑 fixed 和 proxy 场景，与没有对话相比：每秒请求数和 p99 不应变化。记录：浏览器停止读取时一个对话的内存（受水位约束，待定决定第 102 行）；替身立即应答时对话首个事件的耗时；一个令牌在 `max_concurrent_calls` 下每秒的 MCP 调用数。 |
| akio 请求替换掉的权宜实现（A12、A79、A45、A117、A30、A54、A29、A75、A78、A22、A170、A24、A49、A35、A148） | —（akio 请求） | 否 | 否（已实现，未测量） | 对照这些提交之前的 main，同一轮 A/B 测 fixed 和 proxy 场景，HTTP/1.1、h2c 和 h3：访问日志和指标走监听器的响应观察者（`set_observed`，不分配）对比装箱的过滤器，以及每个请求都调用 `limit_body`；代理在 HTTP/1.1 上按长度成帧的下载对比 chunked；第 4 层转发由 akio 的每连接空闲超时关闭对比 akit 的扫描（大量空闲连接）；sockmap 转发经 `akio::ebpf::Tunnel`（以 root 测 TCP 吞吐，同 I51b 一行）；健康检查探测负载走 `akio::timer::after_send` 对比 akit 原来的定时线程。 |
| BitTorrent：客户端和 tracker、`bt_stream` | I151, I152, I154b, I155 | no | no（已实现，未测） | 对照 fit 的角色（fit 对 fit、akit 对 akit 以及混合），在回环地址上和两台主机之间：从一个做种者和从多个做种者下载一个种子的 MiB/s（TCP 和 uTP，加密和明文）、慢磁盘下磁盘池的队列、有和没有 resume 数据时重启到做种的时间、每个种子和每个 peer 的内存；tracker 在 100,000 个种子和 500,000 个 peer 下 HTTP 和 UDP 每秒的 announce 数及其内存；如 fit 的 I205 那样以 fit 的 `bench/bt.sh` 对照 anacrolix 和 libtorrent。 `bt_stream`（I155）：已下载种子的文件整体和按范围流式传输，以 MiB/s 和请求数/秒计，对比 fit 的 `bt_stream` 和提供同一文件的 nginx；边下载边播放的文件（缺少分片的范围的首字节时间，单个做种者）；1,000 个慢客户端占用的内存和槽位。 |
| BitTorrent：tracker 的共享 `store` | I159 | no | no（已实现，未测） | 同一轮 A/B：有无 `store`（回环上的 Redis）时 tracker 每秒的 announce 数，以及两个实例共享一个真实 Redis 6.2+ 时一次往返的开销。 |
| 可选 crate 从核心拆出（只改结构） | I215 | 是（2026-12-03，`18a1b907`，[`bench/results/ab-i215-2026-12-03`](../bench/results/ab-i215-2026-12-03/report.md)） | 否（只改结构） | 没有改动数据路径的代码；在 crate 之间移动代码会改变函数在可执行文件中的位置。与 `34c83777`（之前的提交）同轮 A/B，HTTP/1.1，fixed、static 和 proxy，5 轮交替（`bench/ab.sh`）：fixed 每秒 804k 对 804k 个请求（-0.1%），static 742k 对 747k（-0.7%，来自 B 的一轮 730k），proxy 257k 对 258k（-0.3%），每请求 CPU 和 p99 相当；全部在噪声之内。h2c、HTTPS/1.1 和 h2 上同样测了（[`ab-i215-h2c-https-2026-12-03`](../bench/results/ab-i215-h2c-https-2026-12-03/report.md)）：每个场景和协议都在 -0.5% 到 +0.1% 之间，在噪声之内。 |
| WebDAV：`webdav` 处理器 | I216-I221 | yes（2026-12-03，`0ed68f7e`，[`bench/results/webdav-2026-12-03`](../bench/results/webdav-2026-12-03/report.zh-CN.md)） | no | 在 gpu51 上与 fit `85a71a95` 用同一配置对比，两轮，akit 用 epoll：GET 1 MiB 和 64 MiB 持平（1.03），1 KiB 0.90；PUT 1 KiB 与 1 MiB chunked 持平，64 MiB 0.71-0.85，受磁盘限制（io_uring 上快 3.5-8 倍同样来自磁盘；在 `/dev/shm` 上 akit 的 PUT 为 fit 的 1.2-2.1 倍，epoll 与 io_uring 持平）；1,000 与 10,000 项的 PROPFIND Depth 1 为 fit 的 3.1 和 2.8 倍，`library` 10.7 倍；LOCK/UNLOCK 内存锁 0.93，Redis 0.80（自 akio 的 `LockSystem::release` 起为 1.00，固定于 `bcc7879e`：UNLOCK 曾查两次锁）；峰值 RSS 595 MB 对 269，来自 10,000 项的 PROPFIND（multistatus 整体构建；自 akio 的 ADR-239 起流式输出，固定于 `5ac4ae9f`：10,000 项的 PROPFIND 8 个并发峰值 79 MB、64 个并发 116 MB，此前为 313 和 495）。未测：慢盘下池的队列、`library` 对比 `vod`、跨网络的 Redis、h2c 与 TLS。 |
| 监听器的调度：akio 的默认（epoll 上的工作窃取）对比事件循环 | —（akio 的 A303，决定 91） | 是（2026-11-28，`e3473df3`，[`bench/results/ab-scheduling-2026-11-28`](../bench/results/ab-scheduling-2026-11-28/report.md)） | 否 | 同一个二进制，`AKIO_DEFAULT_SCHEDULING=event-loops` 对比不设置，HTTP/1.1，交替 5 轮（`bench/ab.sh -env-a`）：工作窃取下 `static` 每秒请求少 6.0%（730k 对 776k，每一轮都如此），每个请求的 CPU 多 1.8%，p50 0.36 ms 对 0.16，但 p99 0.58 ms 对 1.25；代理每秒请求相当（+1.5%，在噪声内），每个请求的 CPU 多 18%（25.2 µs 对 21.4），p99 1.09 ms 对 3.83；匿名内存峰值相近（2.6–2.8 和 6.9–7.4 MiB）。akit 跟随 akio 的默认；这部分开销留给 akio 的工作窃取去降低，或由维护者选择事件循环。剩下：h2c 和 TLS，以及完整测试框架。 |

## M0 基础

### I01 工作区骨架与 CI

- **做什么**：Cargo 工作区，按 [工作区结构](#工作区结构) 建立各个空库 crate 和 `akit` 可执行文件；edition 和 MSRV
  与 akio 一致；akio 按 `rev` 固定；每个 crate 都有 `#![forbid(unsafe_code)]`；`clippy.toml`、`deny.toml`、
  `rustfmt.toml`；带 `check`、`test`、`test-changed`、`lint` 的 `Makefile`（或 `xtask`）；CI 运行 fmt、clippy，
  在 macOS 和 Linux 上跑测试（epoll，以及 Docker 中的 io_uring），运行 cargo-deny，并检查每个 `docs/*.md` 都有
  对应的 `.zh-CN.md`。
- **完成标准**：`make check` 在本机和 CI 中通过；空的 `akit --version` 能运行。
- **涉及**：全部为新建。
- **参考**：akio 的 `Cargo.toml`、`deny.toml`、`clippy.toml`、`docs/rules.md`。
- **fit**：`Makefile`、`.github/workflows/ci.yml`。

### I02 配置模型 v0 与严格的 JSON 读取器

- **做什么**：fit 顶层（`listeners`、`routes`、`upstreams`、`admin`、`log`）和 `respond` handler 的 Rust 类型；
  akit 自己的 JSON 读取器（或按 [决定 001](decisions/001-dependency-policy.zh-CN.md) 选定的读取器），拒绝未知字段、
  重复键和错误类型，并给出出错路径；像 fit 一样允许 `//` 与 `/* */` 注释和尾逗号。
- **完成标准**：fit 的 `hello` 示例的 JSON 版能加载；表驱动测试覆盖每种错误及其路径；CI 中对读取器 fuzz 一分钟。
- **涉及**：`akit-config`。
- **fit**：`config`，决定 001（严格解码）。

### I03 核心 trait 与模块注册表

- **做什么**：监听器、匹配器、路由器、中间件、handler、service 和上游的 trait；把配置名（`respond`、`proxy`
  等）映射到模块构造函数的注册表，初始化可以失败，释放时执行清理。模块在编译期注册（没有全局可变状态）。
- **完成标准**：一个测试模块能注册、从配置初始化并被清理；未知模块名报错并写明该名字。
- **涉及**：`akit-runtime`。
- **参考**：akio 的 `Handler`、`Acceptor`，`akio-http` 的 `Router` 和 `Middleware`。
- **fit**：`module`、`runtime`。

### I04 运行时图及其替换

- **做什么**：`compile(config) -> Graph`，图发布前所有模块都已初始化；当前图放在原子指针后面；每个 I/O 线程缓存
  一份，通过 epoch 检查刷新，请求不增减任何共享引用计数；持有某个图的最后一个请求和连接结束时，释放该图（清理其
  模块）。
- **完成标准**：测试在多个 I/O 线程处理请求时从另一线程替换图，每个旧图恰好释放一次；微基准表明每个请求的读取
  不在共享内存上做原子 RMW。
- **涉及**：`akit-runtime`。
- **fit**：`runtime/graph*.go`，决定 004。

### I05 `akit run`：监听器与 `respond`

- **做什么**：在 akio 的 `Engine` 上按配置建立监听器（HTTP/1.1 和 h2c）；`respond` handler（状态码、头、body）；
  没有匹配的路由时返回 404。
- **完成标准**：e2e 测试中，fit 的 `hello` 示例经 HTTP/1.1 和 h2c 应答 `/hello`。
- **涉及**：`akit-listener`、`akit-handler`、`akit`。
- **参考**：akio 的 `Engine::builder`，`akio-http` 服务端。

### I06 CLI、信号与优雅关闭

- **做什么**：`akit run`、`akit validate`、`akit version`，带 fit 的参数（`-c` 可重复，可以是文件或目录）；SIGINT
  和 SIGTERM 触发优雅关闭，带排空超时；退出码与 fit 一致。
- **完成标准**：e2e 测试覆盖 validate 的错误、多个 `-c`，以及关闭时让进行中的请求完成。
- **涉及**：`akit`。
- **fit**：`cmd/fit`、`cli`。

### I07a 兼容性门禁 I：固定夹具、字段清单、测试框架

从 I07 拆分出来，使不依赖配置模型的那一半可以与 I02 并行。

- **做什么**：把 fit 的 `templates/`（三种格式，单文件和 `conf.d` 目录两种形式）和 fit-examples 的每份配置
  按固定提交复制到 `tests/compat/fixtures/`，附上许可证、`SOURCE.md` 和移动固定提交的脚本；fit 接受的每个
  字段路径的清单（`tests/compat/fit-fields.txt`），由开发工具从 fit 的 JSON Schema 生成；枚举夹具并判定每个
  结果的测试框架（有效，或只因 "not supported yet" 且指向清单中的字段而被拒绝）；`docs/compatibility.md`
  附上生成的完整字段清单，每个字段都是"尚不支持"。
- **完成标准**：测试框架用替身校验函数测试；`make check` 检查清单及其表格与固定提交一致。
- **涉及**：`tests/compat`、`tools`、`docs/compatibility.md`。
- **fit**：`templates/`、`schema/fit.schema.json`、`docs/reference/config.md`；fit-examples 的 `examples_test.go`。

### I07b 兼容性门禁接入 validate

- **做什么**：打开 `akit-compat` 的 `compat-gate` feature：其测试对每个夹具调用 `akit_config::from_json_file`（`gate.rs` 中的 `validate_with_akit_config`，随 I23、I24 扩展到 `conf.d` 目录、.conf 和 YAML）
  （文件或 `conf.d` 目录，与 `akit validate -c` 的参数相同）；akit-config 的错误给出路径，由测试框架与字段清单
  匹配；每个夹具要么通过，要么只因 "not supported yet: <field>" 失败；确定校验会打开哪些文件（示例引用的
  文件和 WebAssembly 插件，相对于 fit-examples 根目录），以及 fit 只做 adapt 的 `https` 示例如何处理。读取后
  又被忽略的字段不能通过门禁。
- **完成标准**：门禁在 CI 中运行（`make compat-gate`），其报告已提交；I02 读取的字段已写入
  `tests/compat/supported.txt`。
- **涉及**：`tests/compat`、`akit-config`（如需调整错误路径）、CI。
- **fit**：`cli`（`validate`）、fit-examples 的 `examples_test.go`。
- **实际做法**：不用 feature：门禁是普通测试，`make check` 和 CI 的 `cargo test --workspace` 都会运行。
  akit 还没有读取器的格式的夹具（.conf 和 `conf.d` 直到 I23，YAML 直到 I24）结果为 "format not supported
  yet"；每个结果都是入库的 `tests/compat/gate-report.txt` 中的一行，每次运行都必须与之一致（用
  `make compat-bless` 重写）。校验会为示例打开哪些文件，移到第一个读取示例的迭代 I23 决定。见
  [进展](progress.zh-CN.md)。

### I08 基准框架与基线

- **做什么**：akit 复用 fit 的基准框架（`bench/`）：相同的场景、配置和压测工具，akit 和 fit 都作为被测服务器，与
  nginx、Caddy 和 Traefik 并列；为压测机交叉编译并在其上运行的脚本；用于热路径改动的同轮 A/B 脚本。
- **完成标准**：压测机上五个服务器的基线已提交，并记录机器和提交。
- **涉及**：`bench`。
- **fit**：`bench/README.md`、`bench/ab.sh`。**akio**：`tools/bench`、`quiet.sh`。

## M1 代理核心

### I09 从文件加载证书的 TLS 入口

- **做什么**：基于 `akio-tls` 的 TLS 监听器，证书和私钥来自文件；ALPN 选择 h2 或 http/1.1；按 SNI 在多张证书中
  选择；fit 的 TLS 字段（版本、密码套件、客户端认证）。
- **完成标准**：e2e 测试经 HTTPS 以 HTTP/1.1 和 HTTP/2 访问到路由，并能按 SNI 访问。
- **涉及**：`akit-listener`、`akit-tls`。
- **参考**：`akio-tls` 的 `ServerConfigBuilder::sni_cert`。

### I10 HTTP/3 入口

- **做什么**：基于 `akio-h3` 的 HTTP/3 监听器，共用证书来源；同一 host 的 TCP 监听器上通告 `Alt-Svc`。
- **完成标准**：e2e 测试经 h3 访问到同一路由，并在 h2 上看到 `Alt-Svc`。
- **涉及**：`akit-listener`。
- **实际完成**：还涉及 `akit-config`（`h3` 协议）、`akit-tls`（文件读一次，生成两份配置）、`akit-runtime`
  （`Graph::h3_tls`）和 `akit`（打印的地址）。与 fit 一样，HTTP/3 监听在该监听器 TCP 一侧所用的端口上；见
  [进度](progress.zh-CN.md)。

### I11 路由 v1：host 与 path

- **做什么**：带 host（精确、通配）和 path（精确、前缀）匹配器的路由；先看显式优先级，再按最具体优先，与 fit 的
  排序一致；没有匹配时返回 404。I05 的路由器 v0 已按 fit 的规则逐条扫描路由：把扫描换成按 host 和 path 查找。
  先规范化路径，与 fit 的监听器一致（去掉点段和空段；越过根目录、或在转义里藏了分隔符的路径返回 400）。
- **完成标准**：移植过来的 fit 路由器表驱动测试通过；查找不分配内存；移植过来的 fit 路径规范化测试通过。
- **涉及**：`akit-router`。
- **fit**：`router`。

### I12 静态文件 I

- **做什么**：基于 `akio-http` 的 `Files` 的 `static` handler：根目录、索引文件、ETag、`Last-Modified`、条件请求
  和范围请求、MIME 类型；拒绝路径穿越；缓存未命中时的文件打开不在 I/O 线程上进行。
- **完成标准**：移植过来的 fit 静态文件测试通过，包括穿越尝试。
- **涉及**：`akit-handler`。
- **参考**：`akio-http` 的 `files.rs`。

### I13 静态文件 II

- **做什么**：按 `Accept-Encoding` 选择预压缩副本（`.br`、`.zst`、`.gz`）；`try_files` 回退；大文件用 `sendfile`；
  目录列表默认关闭。
- **完成标准**：测试覆盖协商和回退；一个基准场景用到它。
- **涉及**：`akit-handler`、`bench`。

### I14 基于 HTTP/1 客户端的上游连接池

- **做什么**：带各自服务器的命名上游（`upstreams`）；每个上游一个连接池，基于 akio 的 HTTP/1 客户端，在 akio 允许
  时与监听器共用同一个 engine；限制连接数和等待连接的请求数；图被释放时，连接池先排空再关闭。
- **完成标准**：测试覆盖各项上限、负载下排空连接池，以及拒绝连接的上游。
- **涉及**：`akit-upstream`。
- **参考**：`akio-http` 的 `client.rs`。
- **fit**：`upstream`，决定 004。

### I15 反向代理 I：请求与头处理

- **做什么**：`proxy` handler：请求转发到连接池，响应写回；删除逐跳头；设置 `X-Forwarded-For/-Proto/-Host` 和
  `Forwarded`；可信代理；按 fit 的字段透传或改写 `Host`。
- **完成标准**：移植过来的 fit 头处理测试通过。
- **涉及**：`akit-proxy`。
- **fit**：`handler/proxy`。

### I16 反向代理 II：流式 body 与联动背压

- **做什么**：请求体边到边流式发往上游，响应体流式写回；一侧超过水位时对另一侧 `hold_reads`，在 `on_drain` 时
  恢复；两个方向都支持 chunked 和固定长度；body 上限。
- **完成标准**：在 epoll 和 io_uring 上，用慢客户端和慢上游测试，双向大 body 时内存有上限。
- **涉及**：`akit-proxy`。

### I17 反向代理 III：超时、取消、trailer

- **做什么**：连接、响应头、空闲和总时长超时，按 fit 的方式返回 502 和 504；客户端离开时取消上游请求；透传
  trailer。
- **完成标准**：移植过来的 fit HTTP/1.1 代理一致性测试套件通过。
- **涉及**：`akit-proxy`、`akit-upstream`。
- **拆分**：akio 还做不到的部分移到 I17b。

### I17b 反向代理 III b：响应头与空闲超时、响应头之前的取消、写停滞

- **做什么**：上游的 `response_header_timeout` 和 `response_idle_timeout`（akio API 请求 A36）；客户端在响应头之前
  离开、或经 HTTP/1 在上传中途离开时取消上游请求（A37、A38）；`limits.write_stall_timeout`，重载时也生效（A38）。
- **完成标准**：移植过来的 fit `TestResponseHeaderTimeout`、`TestResponseIdleTimeout` 和 `TestClientAbort` 的其余
  部分通过。
- **涉及**：`akit-proxy`、`akit-upstream`、`akit-listener`、`akit-config`。
- **拆分**：akio 的 h2 客户端尚未遵守的部分（h2 上的超时和取消，akio API 请求 A66）在 I18b 之前由
  `akit_upstream::h2` 的定时检查完成，I18b 起交给 akio。

### I18 HTTP/2 与 h2c 上游

- **做什么**：基于 akio 的 `H2Client`，经 h2 和 h2c 访问上游，带逐流背压和每连接流数上限。
- **完成标准**：一致性测试套件对 h2 和 h2c 上游都通过。
- **涉及**：`akit-upstream`、`akit-proxy`。
- **参考**：`akio-http` 的 `h2client.rs`。
- **拆分**：akio 的 h2 客户端还做不到的部分移到 I18b。

### I18b HTTP/2 上游 II：由 akio 重置、计时和控制节奏的流

- **做什么**：用 akio 的 h2 客户端替换 I18 在 `akit_upstream::h2` 中的权宜之计：放弃的流被重置，`response_timeout`
  由 akio 启用，请求 trailer 能发出（akio API 请求 A51）；h2 下载按流暂停、上传按流控制节奏（A52）；每个连接按服务器的
  `SETTINGS_MAX_CONCURRENT_STREAMS` 确定流数，拨号受上游 `connect_timeout` 限制，ALPN 未选择 h2 时 `h2` 回退到
  HTTP/1.1（A53）；响应头超时、空闲超时和取消令牌由 akio 遵守（A66），定时检查中对它们的检查去掉。
- **完成标准**：h2 代理测试中的 `request_trailers` 通过；在 epoll 和 io_uring 上，慢客户端和慢上游经 h2 时内存有界，
  与 I16 的测试在 HTTP/1.1 上所示一致。
- **涉及**：`akit-upstream`、`akit-proxy`。

### I19 负载均衡 v1

- **做什么**：轮询、加权轮询和最少连接；在 fit 的结果允许时状态按 I/O 线程保存，必须共享时才共享。
- **完成标准**：分布测试在容差内符合 fit 的预期。
- **涉及**：`akit-upstream`。

### I20 被动健康检查

- **做什么**：服务器在一个时间窗内失败 N 次后标记为下线，超时后恢复，与 nginx 的 `max_fails` / `fail_timeout`
  一致。
- **完成标准**：测试覆盖标记下线、恢复，以及所有服务器都下线。
- **涉及**：`akit-upstream`。

### I21 访问日志

- **做什么**：采用 fit 格式和字段的结构化访问日志，按 I/O 线程缓冲，由一个有界的写线程写出；缓冲满时丢弃日志行并
  计数，而不是阻塞。
- **完成标准**：测试覆盖各字段，以及写入比流量慢的情况。
- **涉及**：`akit-observe`。
- **fit**：`observe`、`logs`。

### I22 SIGHUP 重载

- **做什么**：SIGHUP 构建新图并替换；配置有误时保留正在运行的图；地址没变的监听器保留。新增和移除的监听器使用
  A1（已在 akio `a9a620ab` 上完成；之前用的 `adopt_tcp` 临时措施已去掉）。
- **完成标准**：e2e 测试在有流量时重载，没有失败的请求。
- **涉及**：`akit`、`akit-runtime`、`akit-listener`。

### I23 .conf 读取器

- **做什么**：把 fit 的 .conf 格式读入同一模型，错误带行号和列号；按 fit 的合并方式处理拆分的文件和目录；兼容性
  门禁的钩子用它读取 .conf 文件和 `conf.d` 目录，并确定校验会为示例打开哪些文件（示例引用的文件和 WebAssembly
  插件，相对于 fit-examples 根目录，以及替身密钥），这一项从 I07b 移到这里。
- **完成标准**：fit 模板和 fit-examples 中的每个 .conf 读入的模型与对应的 JSON 版相同。
- **涉及**：`akit-config`、`tests/compat`。
- **fit**：`docs/reference/fit.md`、`config`（.conf 解析器），决定 021。

### I24 YAML 读取器

- **做什么**：把 YAML 读入同一模型，范围是 fit 接受的子集（用决定说明确定：akit 自己的读取器或某个 crate，依据
  决定 001）。
- **完成标准**：fit 的 YAML 模板读入的模型与对应的 JSON 版相同。
- **涉及**：`akit-config`。
- **fit**：决定 019。

### I25 M1 一致性测试与报告

- **做什么**：在 HTTP/2 入口上运行 h2spec；在 HTTP/1.1 和 HTTP/2 上运行移植过来的一致性测试套件；静态文件和代理
  的基准；10k 和 100k 连接时每个空闲连接的内存。
- **完成标准**：带 *akit 的现状* 的 M1 报告已提交，路线图中 M1 的退出标准满足。
- **涉及**：`bench`、`tests`。
- **已完成**（[M1 报告](../bench/results/m1-report-2026-11-25.zh-CN.md)）：h2spec 145/145；一致性测试套件
  `crates/akit/tests/conformance.rs` 通过（依赖 akit-proxy 对 A169 的临时措施）；基准与 1 万、10 万空闲连接的内存已发布，
  HTTPS/1.1 和代理内存需要 akio 的 A172 和 A171（在 akio 分支上，尚未锁定）。性能目标中静态文件达到，代理吞吐量、代理 p99
  以及空闲 HTTP/1.1 和 TLS 内存尚未达到。

## M2 动态配置与 TLS

### I26 Admin API I：加载、读取、版本

- **做什么**：监听 localhost 或 Unix 套接字的 Admin API：加载整份配置、读取配置、版本和 ETag，路径和请求体与 fit
  一致。
- **完成标准**：移植过来的 fit 对这些路径的 Admin API 测试通过。
- **涉及**：`akit-admin`。
- **fit**：`admin`，决定 005。
- **已完成**（决定 006）：运行在自己的 akio 引擎上，加载由控制线程经 I22 的重载应用；Unix 套接字自 akio A23 起支持
  （2026-11-25），拒绝请求体后关闭连接要等 A24。

### I27 Admin API II：局部修改、回滚、认证

- **做什么**：按路径局部修改，回滚到更早的版本，可选认证，通过 ETag 拒绝并发写入。
- **完成标准**：测试覆盖冲突、回滚和认证。
- **涉及**：`akit-admin`。
- **fit**：`admin`，决定 005 的 I25 更新。
- **已完成**（决定 006 的 I27 更新）：`PUT`、`PATCH` 和 `DELETE /config[/<pointer>]`，`POST /rollback/{n}`、
  `POST /reload` 和 `?dry_run=1`，每个修改都在为应用排序的锁下从正在运行的配置做出；`admin.token_file`。
  API 的 TLS（以及随之而来的非回环地址）没有做；401 之后关闭连接要等 A24。

### I28 运行时的监听差量

- **做什么**：替换时绑定新地址，移除的地址带超时排空，不变的保留，与 I22 在 SIGHUP 时的做法相同（基于 A1，`adopt_tcp` 临时措施已去掉）。依赖 akio A1。
- **完成标准**：测试在有流量时增删监听器，没有失败的请求。
- **涉及**：`akit-listener`、`akit-runtime`。
- **fit**：`listener.Server.Reload`、`Plan` 和 `binding.same`；`listener/reload_test.go`。
- **已完成**：在 I22 的运行时监听器之上，按 fit 的 `binding.same` 决定是否保留监听器：证书文件和 `tls.acme` 名字可以变
  （由它的管理器提供新的证书），客户端 CA 按内容比较。服务 h3 的启动监听器仍等待 A22；排空时在空闲 HTTP/1 连接上发出的
  请求会遇到关闭（A54）。

### I29 文件 provider

- **做什么**：监视配置文件（按 fit 的决定采用轮询），并经与 Admin API 相同的路径应用改动。
- **完成标准**：测试覆盖修改、错误的修改和被删除的文件。
- **涉及**：`akit-admin`。
- **fit**：决定 006。

### I30 证书管理与存储

- **做什么**：放在 trait 后面的证书管理器，带文件系统存储和锁；按 SNI 从中取证书提供服务；重新加载时不丢握手。
- **完成标准**：测试覆盖存储、加锁，以及有流量时替换证书。
- **涉及**：`akit-tls`。
- **fit**：`tlsmgr`。

### I31 ACME I：账户、订单、HTTP-01

- **做什么**：akit 自己的 ACME 客户端，基于 `akio-crypto`（JWS、ECDSA）和 `akio-x509`（CSR），不在 I/O 线程上
  运行；账户、订单，HTTP-01 由监听器应答。
- **完成标准**：针对 Pebble 的测试能签发证书。
- **涉及**：`akit-tls`。
- **fit**：决定 007。

### I32 ACME II：TLS-ALPN-01、续期、OCSP

- **做什么**：TLS-ALPN-01；在到期前续期，带抖动和退避；OCSP stapling。
- **完成标准**：针对 Pebble 的测试覆盖 TLS-ALPN-01 和续期；stapling 有检查。
- **涉及**：`akit-tls`。
- **已完成**：TLS-ALPN-01，按有效期和按 ARI（RFC 9773）续期，为 ACME 的证书以及受信任根证书下的文件证书装订 OCSP。
  用系统根证书为文件证书装订等待 akio A57；握手后关闭 `acme-tls/1` 连接等待 A58。

### I33 默认 HTTPS

- **做什么**：除非另有配置，配置中的每个主机名都获得证书；HTTP 跳转到 HTTPS；fit 的默认值和关闭选项。
- **完成标准**：只写了主机名的配置能针对 Pebble 提供 HTTPS。
- **涉及**：`akit-tls`、`akit-runtime`。
- **已完成**：fit 的 `auto_https` 在 `akit-config` 中实现（读配置时生成或补全监听器），重定向在 `akit-listener` 的分发器中；
  只写一个主机名的配置通过生成的 `http` 监听器上的 HTTP-01 从 Pebble 获取证书，并在 `https` 上服务。

### I34 按需 TLS

- **做什么**：在握手时为 "ask" 端点允许的名字签发证书，带限流。依赖 akio A2（由稍后完成的回调选择证书）。
- **完成标准**：测试覆盖允许、拒绝和被限流的名字，签发期间 I/O 线程从不阻塞。
- **涉及**：`akit-tls`。
- **已完成**：fit 的 `acme.on_demand` 和 `tls.on_demand`；询问（akio-http 的异步客户端）和 ACME 工作线程接收名字时，
  握手的 `CertDone` 等待；fit 对询问、速率、名字数和闲置名字的上限；针对 Pebble 的真实握手测试。

### I35 主动健康检查

- **做什么**：HTTP 和 TCP 探测，带间隔、阈值和抖动，在 akio 的客户端上运行。
- **完成标准**：停止应答的上游在其时间窗内退出轮转，之后能恢复。
- **涉及**：`akit-upstream`。

### I36 负载均衡 v2

- **做什么**：随机、P2C，按 IP、头、cookie 或 URI 的一致性哈希，基于 cookie 的会话保持。
- **完成标准**：分布和会话保持测试通过。
- **涉及**：`akit-upstream`。

### I37 Prometheus 指标

- **做什么**：按路由器、service 和上游的指标；连接和连接池的 gauge；重载和证书到期；akio 的 engine 指标；采用 fit
  的指标名。
- **完成标准**：抓取测试对照 fit 检查名字和标签。
- **涉及**：`akit-observe`。

### I38 M2 退出：频繁替换测试与 staging 证书

- **做什么**：有流量时进行数千次替换；一张 Let's Encrypt staging 证书；健康检查时间窗测试。
- **完成标准**：路线图中 M2 的退出标准满足，结果记录在 progress 中。
- **涉及**：`tests`、`bench`。
- **已完成**：频繁替换测试（`crates/akit/tests/churn.rs`：在 `akit run` 下经 SIGHUP 和 Admin API 替换 2000
  次，以及在进程内经 `Listeners::reload` 在 epoll 和 io_uring 上替换）和健康检查时间窗测试（`health_window.rs`）
  通过；只写了主机名的配置经 `akit run` 从 Pebble（在基准主机的 Docker 中）取得证书并提供 HTTPS（`acme_m2.rs`）。
  频繁替换测试发现每次重载都重建所有上游的连接池（逐个重新拨号，健康状态重置）：现在未变的上游像 fit 一样保留连接池。
  同一测试于 2026-11-26 在一台公网主机上为一个公网域名对 Let's Encrypt 的 staging CA（`AKIT_ACME_STAGING_NAME`）运行
  通过，证书由 `(STAGING) Baloney Bulgur YE2` 签发（见 [progress](progress.zh-CN.md)）。

## M3 网关能力

### I39 匹配器 v2 与表达式

- **做什么**：method、头、query、远端 IP 和 CIDR、正则路径（`akio-regex`），以及组合它们的 fit 表达式语言；在编译
  配置时编译。
- **完成标准**：移植过来的 fit 匹配器测试通过；查找仍不分配内存。
- **涉及**：`akit-router`。

### I40 重写、跳转与头处理

- **做什么**：路径重写、去前缀、跳转、请求头和响应头修改，值在编译时构建。
- **完成标准**：移植过来的 fit 相关测试通过。
- **涉及**：`akit-middleware`。

### I41 限流、并发与大小限制

- **做什么**：按键限流（令牌桶）、并发限制、请求大小限制；在精度允许时状态按 I/O 线程分片。
- **完成标准**：测试覆盖每种限制在低于、等于和超过上限时的表现。
- **涉及**：`akit-middleware`。

### I42 Basic 认证与 mTLS

- **做什么**：Basic 认证，密码哈希以常数时间比较；按路由要求客户端证书。
- **完成标准**：测试覆盖两者；哈希计算较慢时（bcrypt）不在 I/O 线程上校验。
- **涉及**：`akit-middleware`、`akit-tls`。

### I43 ForwardAuth

- **做什么**：认证请求经 akio 的客户端发出；请求等待时不占用线程；按 fit 的字段复制头。
- **完成标准**：测试覆盖允许、拒绝、慢的和宕掉的认证服务器。
- **涉及**：`akit-middleware`。

### I44 JWT 与 JWKS

- **做什么**：每个请求校验 JWT；JWKS 由控制面拉取并缓存。
- **完成标准**：测试覆盖各算法、过期、密钥轮换和 JWKS 不可用。
- **涉及**：`akit-middleware`。

### I45 重试、熔断、按路由超时

- **做什么**：带预算和幂等规则的重试；熔断；按路由超时。
- **完成标准**：测试覆盖每一项，包括无法重放的 body。
- **涉及**：`akit-proxy`、`akit-upstream`。

### I46 加权服务、镜像、故障转移

- **做什么**：按权重拆分的 service，镜像到第二个 service 且不等待它，以及故障转移。
- **完成标准**：测试覆盖分布、慢的镜像和故障转移。
- **涉及**：`akit-upstream`、`akit-proxy`、`akit-config`。

### I47 压缩

- **做什么**：按请求协商 gzip、zstd 和 brotli，流式压缩，跳过已压缩的类型。
- **完成标准**：测试覆盖协商和流式压缩；基准与 fit 对比。
- **涉及**：`akit-middleware`。
- **参考**：`akio-http` 的 `compress`、`akio-deflate`、`akio-zstd`、`akio-brotli`。

### I48 fit 的其余中间件

- **做什么**：fit 配置参考中列出、akit 尚未实现的每个中间件（CORS、请求 ID、IP 头等），各自带移植过来的测试。
- **完成标准**：兼容性门禁不再把任何中间件列为不支持。
- **涉及**：`akit-middleware`。
- **基于**：本迭代加进 akio 的 akio API 需求 A32（ADR-115）。除 `cache`（I67）和 `wasm`（I71）外，fit 有而 akit
  缺的只剩 `rewrite` 的 `regexp` 与 `replacement`，以及 `redirect` 的 `to` 中正则的分组。

### I49 WebSocket 代理

- **做什么**：双向背压的 WebSocket 代理，从 HTTP/1.1、HTTP/2 和 HTTP/3 入口到 HTTP/1.1 上游。
- **完成标准**：每个入口上带慢对端的端到端测试通过。
- **涉及**：`akit-proxy`。
- **参考**：`akio-ws`。
- **基于**：本迭代加进 akio 的 akio API 需求 A93 和 A94（ADR-113）。

### I50 gRPC 代理

- **做什么**：经 h2c 和 TLS 上游的 gRPC，传递 trailer 和 deadline，支持一元调用和流式调用。
- **完成标准**：针对 grpc-go 的端到端测试通过。
- **涉及**：`akit-proxy`。
- **拆分**：端到端测试是 fit 的测试，移植到 akio-grpc 的客户端和服务器上（fit 在 fib 的 gRPC 上
  运行它们）；针对 grpc-go 的运行需要 akit 的 CI 没有的 Go 工具链，留给一个互操作任务。

### I51 TCP 与 UDP 代理

- **做什么**：TCP 和 UDP 的四层路由，带联动背压和超时；监听器要求时使用 eBPF sockmap 中转。
- **完成标准**：带慢对端的测试通过；基准与 fit 和 nginx 的 `stream` 对比。
- **涉及**：`akit-l4`。
- **拆分**：eBPF sockmap 中转移到 I51b；基准由维护者的任务完成（规则 30）。

### I51b eBPF sockmap 中转

- **做什么**：在监听器要求、且内核与权限允许时，`tcp` 服务的连接在内核中拼接（akio 的 `ebpf::Relay`），否则
  退回 I51 的中转；空闲超时依据套接字的字节计数。
- **完成标准**：有一个字段开启它（fit 没有：作为 akit 的扩展，或先加进 fit）；在 Linux 6.15+ 上以 root 运行的
  测试覆盖拼接、回退和空闲超时。
- **涉及**：`akit-l4`、`akit-config`。
- **状态**：已完成（2026-11-25）：`listeners[].sockmap`，akit 的扩展字段
  （[决策 010](decisions/010-sockmap-relay.zh-CN.md)）；使用已锁定版本中 akio 的转发，在 akio API 需求 A170 之前通过文档中
  隐藏的 `Conn::inner` 访问；见进度日志。

### I52 SNI 分流与 PROXY protocol

- **做什么**：按 SNI 分流 TLS 而不终止；接收和发送 PROXY protocol v1/v2。依赖 akio A4 和 A5。
- **完成标准**：测试覆盖两者，包括被截断或伪造的 PROXY 头。
- **涉及**：`akit-l4`、`akit-listener`。
- **基于**：akio API 需求 A4 和 A5（ADR-095），以及本迭代加进 akio 的 A105（ADR-118：请求的对端取自 PROXY 头）。

### I53 一个端口多种协议

- **做什么**：由 akio-mux 把一个监听器拆分为 HTTP、TLS（终止或按 SNI 透传）、gRPC、SOCKS 和自定义协议，带嗅探
  上限和超时。
- **完成标准**：一个端口同时提供 HTTP/1.1、HTTP/2、按 SNI 的 TLS 透传和 SOCKS。
- **涉及**：`akit-listener`。
- **拆分**：共享端口上的 SOCKS 归入 I55，由它实现 fit 的正向代理（`socks` 与 `listeners[].socks`）并加上
  对应的 akio-mux 路由；I53 在一个端口上提供 HTTP/1.1、HTTP/2（h2c 和 h2）、HTTPS、按 SNI 的 TLS 透传和原始
  TCP，同 fit 不带 `socks` 时的 `sniff`。gRPC 属于 HTTP/2；自定义协议即没有 `server_names` 的服务所接管的连接。

### I54 上游 TLS

- **做什么**：到上游的 TLS，支持自定义 CA、客户端证书和覆盖 SNI。
- **完成标准**：测试覆盖每一项。
- **涉及**：`akit-upstream`。
- **基于**：本迭代加进 akio 的 akio API 需求 A108 和 A109（ADR-117）。

### I55 SOCKS 与 CONNECT

- **做什么**：基于 `akio-socks` 和 HTTP CONNECT 的正向代理，带认证和上限。
- **完成标准**：测试用慢对端覆盖两者；一个端口在 HTTP、TLS 和 `tcp` 旁同时提供 SOCKS（从 I53 转来：在
  akit-listener 的 `sniff` 中加一条 `Rule::Socks5`/`Rule::Socks4` 路由）。
- **涉及**：`akit-l4`、`akit-listener`、`akit-handler`（`forward_proxy`）、`akit-config`。
- **基于**：akio API 需求 A132 和 A133（ADR-119：隧道的上游连接建立后，按所请求的名字和两端地址检查；独立的
  连接超时；SOCKS 客户端取受信任 PROXY 头中的客户端），由本迭代加入 akio。
- **拆分**：“认证”按 fit 的做法：fit 的正向代理不认证任何人，而是按 `clients` 和目的地规则判定，akit 也一样。
  经 HTTP/2 和 HTTP/3 的 HTTP CONNECT（fit 的 `forward_proxy` 也支持隧道）随 akio API 需求 A134 实现
  （2026-11-25）；此前这样的 CONNECT 应答 501。

### I56 M3 退出

- **做什么**：每个中间件的一致性测试和基准；M3 报告。
- **完成标准**：路线图中 M3 的退出标准满足。
- **涉及**：`tests`、`bench`。
- **状态**：已完成（2026-11-25）：每条标准都满足；[M3 报告](../bench/results/m3-report-2026-11-25.zh-CN.md)
  包含各中间件与 fit 的基准对比（`bench/modules.sh`）和完整的基准套件运行。`crates/akit/tests/workers.rs`
  （fit 的 `test/workers`）检查没有模块阻塞 I/O 线程；新增的慢对端测试是 WebSocket 的慢上游和 UDP 的。没有
  akio 需求，没有决策记录。

## M4 平台集成

### I57 Provider 框架与生效配置

- **做什么**：provider 走同一条编译路径；fit 的合并规则；一个 Admin API 端点，展示生效配置及其各部分的来源。
- **完成标准**：测试覆盖合并和该端点。
- **涉及**：`akit-provider`、`akit-admin`。
- **fit**：决策 009。

### I58 Docker provider

- **做什么**：Docker label 作为配置，经 Unix 套接字上 akio 的 HTTP 客户端跟踪事件流。
- **完成标准**：Docker Compose 示例在服务启动和停止时随之路由。
- **涉及**：`akit-provider`。
- **fit**：决定 010。
- **状态**：已完成（2026-11-24），附带 akio API 需求 A135（ADR-120）；见进度日志。

### I59 Kubernetes Ingress

- **做什么**：akit 自己的 watch 客户端（经 HTTP/2 的 list 和 watch），把 Ingress 转为路由。
- **完成标准**：针对 kind 集群的测试按 Ingress 路由。
- **涉及**：`akit-provider`。
- **fit**：决策 011。
- **状态**：已完成（2026-11-24），没有 akio API 需求；测试与 fit 的一样针对一个假 API 服务器，经 HTTP/2
  和 HTTP/1.1，而非 kind 集群；见进度日志。

### I60 Kubernetes Gateway API 与一致性测试

- **做什么**：HTTPRoute、GRPCRoute、TLSRoute、TCPRoute、UDPRoute；一致性测试套件。
- **完成标准**：akit 通过 `GATEWAY-HTTP` profile。
- **涉及**：`akit-provider`。
- **fit**：决定 012。
- **状态**：已完成（2026-11-25），没有 akio 需求；移植了 fit 的转换、状态回写及其测试，与 fit 一样针对
  假 API 服务器；针对 kind 集群运行一致性测试套件的方法写在
  [tests/conformance](../tests/conformance/README.zh-CN.md) 中，留给维护者运行；见进度日志。

### I61 Consul 与 etcd

- **做什么**：来自 Consul（HTTP）和 etcd（与 fit 一样经 etcd 在客户端端口上提供的 JSON 网关访问其
  v3 API；最初计划基于 `akio-grpc`）的服务目录和 KV 配置。
- **完成标准**：针对两者的测试能跟踪变化。
- **涉及**：`akit-provider`。
- **fit**：决策 013。
- **状态**：done（2026-11-24），没有 akio 请求：两者都基于 akio 的 HTTP 客户端，Consul 用阻塞
  查询，etcd 用流式 watch；见进度日志。

### I62 共享证书存储

- **做什么**：证书存储在 Redis、etcd 或 Consul 中并带锁，让多个实例共享签发。
- **完成标准**：两个实例共享一张证书，只签发一次。
- **涉及**：`akit-tls`。
- **fit**：决策 014。
- **状态**：已完成（2026-11-25），没有 akio 请求：经 akio 的连接以 RESP2 访问 Redis，经 akio 的 HTTP
  客户端访问 etcd 和 Consul；挑战在 fit 的“挑战进行中”标记之后共享；见进度日志。

### I63 仪表盘

- **做什么**：由 akit 提供 fit 的只读仪表盘页面。
- **完成标准**：页面展示路由器、service、上游健康状态、证书和版本。
- **涉及**：`akit-admin`。
- **状态**：已完成（2026-11-24），无需 akio API 需求；见进度日志。

### I64 OpenTelemetry

- **做什么**：追踪，上下文传递到上游；OTLP 导出追踪和指标，批量处理且不在 I/O 线程上进行。
- **完成标准**：测试中追踪数据到达 collector。
- **涉及**：`akit-observe`。
- **状态**：done（2026-11-24），没有 akio 请求：fit 的 tracer 跑在 akio 的 HTTP 客户端上
  （[决策 007](decisions/007-opentelemetry.zh-CN.md)）；见进度日志。

### I65 打包

- **做什么**：Linux（amd64、arm64）的静态 musl 二进制和 macOS 构建；容器镜像；与 fit 相同的 Helm chart 和
  systemd unit。
- **完成标准**：发布流程产出它们并附校验和。
- **涉及**：`deploy`、CI。
- **状态**：done（2026-11-25），没有 akio 请求：用 `rust-lld` 链接的静态 musl 二进制
  （[决策 009](decisions/009-packaging.zh-CN.md)）；见进度日志。

### I66 M4 退出

- **做什么**：CI 中运行一致性测试和 Compose 示例；M4 报告。
- **完成标准**：路线图中 M4 的退出标准满足。
- **状态**：已完成（2026-11-25），没有改动 akit 代码，也没有 akio 需求：Gateway API 的
  `GATEWAY-HTTP` core 在 v1.3.0 上通过（通过 33，失败 0，跳过 0，
  [报告](../tests/conformance/reports/gateway-http-v1.3.0-2026-11-25.yaml)），Docker Compose 示例
  （[deploy/compose](../deploy/compose/README.zh-CN.md)）在其容器扩缩、停止和启动时按标签路由；两者都
  在 CI 中运行；[M4 报告](../bench/results/m4-report-2026-11-25.zh-CN.md)；见进度日志。

## M5 缓存与扩展

### I67 缓存 I：内存层与 RFC 9111

- **做什么**：`Cache-Control`、`Vary`、校验器、`Age`；有上限的内存层。
- **完成标准**：RFC 9111 测试通过。
- **涉及**：`akit-cache`。
- **状态**：已完成（2026-11-24），基于 akio API 需求 A111–A113（ADR-116）；见进度日志。

### I68 缓存 II：磁盘层、缓存锁、stale

- **做什么**：基于逻辑池的磁盘层；缓存锁，使一次未命中只回源一次；stale-while-revalidate 和 stale-if-error。
- **完成标准**：缓存击穿测试只产生一次上游请求；磁盘 I/O 从不在 I/O 线程上运行。
- **涉及**：`akit-cache`。
- **状态**：已完成（2026-11-24）；磁盘线程池直接基于 `akio-pool`，是 akio API 需求 A117 的权宜之计；见进度日志。

### I69 缓存 III：清除与标签

- **做什么**：经 Admin API 按键和标签清除。
- **完成标准**：测试覆盖两者。
- **涉及**：`akit-cache`、`akit-admin`。

### I70 `akit build`

- **做什么**：把用户的 crate 作为模块构建进 akit（生成一个注册它们的工作区），就像 `fit build` 对 Go 模块所做的；
  模块开发指南。
- **完成标准**：一个示例模块能构建进去并提供服务。
- **涉及**：`akit`、`docs`。

### I71 WASM I：运行时与 ABI

- **做什么**：选定运行时（决定说明：wasmi、wasmtime 或其他，对照 fit 的 wazero 测量）；fit 的 ABI；插件运行在自己
  的池上，带时间和内存上限。
- **完成标准**：fit 的改头插件无需改动即可运行，开销经过测量且有上限。
- **涉及**：`akit-plugin`。
- **fit**：决定 017、018。
- **状态**：已完成（2026-11-25），基于 akio 的 `akio-wasm`（ADR-125，W1–W4；akio API 需求 A165）和
  `Context::req_mut`（A33），见[决定 008](decisions/008-wasm-runtime.zh-CN.md)；开销留给基准测试任务（规则 30，见上表）；
  见进度日志。

### I72 WASM II：Proxy-Wasm 子集

- **做什么**：fit 支持的 Proxy-Wasm 子集。
- **完成标准**：移植过来的 fit Proxy-Wasm 测试通过。
- **涉及**：`akit-plugin`。
- **fit**：决定 018、023。
- **状态**：已完成（2026-11-25），基于 akio 的挂起响应头和响应体过滤器（ADR-128，akio API 需求 A166 和 A167），
  见[决定 011](decisions/011-proxy-wasm.zh-CN.md)；开销留给基准测试任务（规则 30，见上表）；见进度日志。

### I73 `akit adapt` 与 `akit fmt`

- **做什么**：.conf、YAML 和 JSON 之间的转换；与 fit 一致的格式化。
- **完成标准**：在 fit 的模板上往返转换无损。
- **涉及**：`akit-config`、`akit`。

### I74 nginx 与 Caddyfile 转换器

- **做什么**：针对 fit 所转换子集的转换器，列出跳过的内容。
- **完成标准**：fit 的转换器样例得到相同输出。
- **涉及**：`akit-config`。

### I75 FastCGI

- **做什么**：FastCGI handler，带流式 body、连接池和超时。
- **完成标准**：针对 php-fpm 的测试通过。
- **涉及**：`akit-handler`。
- **状态**：done（2026-11-24）；它的 PHP-FPM 测试（fit 的 `TestPHPFPM`）在 I76 中于基准测试主机上运行，对照
  `php:8.4-fpm` 镜像里 PHP 8.4.28 的 FPM，在 epoll 和 io_uring 上都通过。

### I76 M5 退出

- **做什么**：缓存与 nginx 的 `proxy_cache` 对比；WASM 开销；转换器样例；M5 报告。
- **完成标准**：路线图中 M5 的退出标准满足。
- **状态**：done（2026-11-25）。[M5 报告](../bench/results/m5-report-2026-11-25.zh-CN.md)，含 *akit 的位置*：每条标准都成立。
  缓存保存了 nginx 的 `proxy_cache` 保存的内容，速率是它的 1.5 到 6.2 倍，1,000 个客户端的击穿只取一次
  （`bench/stampede.sh`）；fit 的 `headers` 插件，两边同一个 `.wasm`，让 akit 每个请求多花 14.7 µs，有界，是 fit 的两倍
  （akio API 请求 A180）；fit 的 nginx 样例中的每条指令都被转换或列出（探测测试）。见进度日志。

## 1.0

### I77 Fuzz

- **做什么**：配置读取器、路由器、代理的头处理、PROXY protocol 和缓存的 fuzz 目标；CI 中跑固定时长，定时任务中
  跑得更久。
- **完成标准**：每个解析器都有目标，语料已提交。
- **涉及**：`fuzz/`（自成一个 workspace 的 cargo-fuzz 项目，每个解析器一个目标）、被 fuzz 的每个 crate 中的 `fuzzing`
  feature 和模块、`.github/workflows/ci.yml` 和 `fuzz.yml`。PROXY protocol 和 ClientHello 的解析器属于 akio-mux，在
  akio 中 fuzz；akit fuzz 它用这些解析器读到的内容。

### I78 配置参考与指南

- **做什么**：从代码生成的配置参考；入门；从 fit、nginx、Caddy 和 Traefik 迁移；全部中英双语。
- **完成标准**：模型中的每个字段都出现在参考中。
- **状态**：已完成（2026-11-26）。[配置参考](reference/config.zh-CN.md)的表格由 `tools/config-reference.py` 根据 fit 的 schema 和
  akit-config 读取的字段生成，并由 `reference_matches_akit_config` 与 `model.rs` 对应；[指南](guides/README.zh-CN.md)，其中包括从 fit、
  nginx、Caddy 和 Traefik 迁移；文档中的每个配置示例都由 `crates/akit/tests/docs_examples.rs` 交给 `akit validate` 检查。见开发进度的日志。

### I79 v1 冻结与兼容性

- **做什么**：配置 schema 和 Admin API 冻结为 v1，与 fit 的 v1 相同；一份说明哪些内容保持稳定的兼容性文档。
- **完成标准**：兼容性门禁在每个 fit 模板上通过，没有不支持的字段。
- **状态**：已完成（2026-11-26）。[政策](compatibility.zh-CN.md#v1哪些保持稳定)即 akit 所提供部分的 fit v1；v1 的范围冻结在
  `tests/compat/v1` 中，由 `tools/v1-freeze.py`（配置）和 `v1_surface_is_frozen`（Admin API）把关，任何未标记为兼容增加的改动都会使其
  失败（[决定 029](decisions/029-v1-freeze.zh-CN.md)）；fit 改名字段的旧名按 fit 的警告读取；开始读取 `limits.max_header_bytes`、
  `max_conns`、`max_write_queue_bytes` 和 `engine`（[决定 028](decisions/028-engine-on-akio.zh-CN.md)）。每个 fit 模板都通过且没有被拒绝的
  字段（6 个中 6 个，与之前相同）；fit-examples 中仍有字段被拒绝的网关示例等待 akio（I79b）；其余属于 1.0 之后的路线。见开发进度的日志。

### I79b 门禁仍拒绝的网关示例

- **做什么**：基于 akio 的跨连接预算（A214）支持 `limits.max_pending_bytes`，使 fit-examples 的 `limits` 和 `proxy` 有效；只有 `h2c`
  的监听器（A168），使 `grpc` 有效；`limits.max_conns` 只计入被接受的连接（A215）。
- **完成标准**：1.0 之后路线以外的 fit-examples 配置都不被拒绝（门禁报告只列出 `bittorrent`、`console`、`llm`、`logging`、媒体、
  `streaming`、`sync`、`tunnel` 和 `webrtc` 的示例），每个字段都用 `make v1-bless` 标记。

### I80 为安全审查做好准备

- **做什么**：威胁模型；`cargo audit` 和 `cargo deny` 无问题；外部审查的范围（TLS 处理、Admin API、插件沙箱）。
- **完成标准**：审查可以开始。
- **状态**：已完成（2026-11-26）。[威胁模型](security/threat-model.zh-CN.md)（资产、信任边界、每种攻击及应对它的代码和测试、15 项已知局限
  及其计划），[审查范围](security/review-scope.zh-CN.md)（TLS 处理、Admin API 与仪表盘、插件沙箱、带 I77 模糊测试目标的请求解析与头处理、
  sockmap 路径；akio 的内部和 akit 尚未实现的部分不在范围之内），以及 [SECURITY.zh-CN.md](../SECURITY.zh-CN.md)（报告方式、支持的版本）。
  `cargo deny check` 和 `cargo audit -D warnings` 无问题，由 `.github/workflows/security.yml` 在每次改动和每天运行，同时运行
  `tools/release-deps.py`，它让发布二进制只依赖 akio（[决定 030](decisions/030-supply-chain-checks.zh-CN.md)）。修复了按需 TLS 的
  `https://` ask URL：其客户端没有任何 CA。见开发进度的日志。

### I80b 安全加固

- **做什么**：[威胁模型的已知局限](security/threat-model.zh-CN.md#已知的局限)中属于 akit 的各项，以及外部审查陆续给出的发现：
  - L2：`GET /config`、`/versions/{n}` 和 `/config/effective` 对内联的密钥脱敏，像 fit 的控制台显示 `[redacted]` 那样。
  - L3：对组或其他用户可读的密钥和私钥文件发出警告；存储目录收紧到 0700，并在重命名后同步。
  - L4：向回环之外的地址明文发送令牌或密码时发出警告（ACME、Consul、etcd、Redis、经 `tcp://` 的 Docker、kubeconfig 的 `http://` 服务器
    或 `insecure-skip-tls-verify`）。
  - L6：正向代理的指南写明，除非 `deny` 列出，否则私有地址段可达，并且没有认证。
  - L7：参照 fit 的行为决定指向 `static` 根目录之外的符号链接。
  - L8：基于 akio-tls 的选项检查客户端证书的吊销（CRL）。
  - L9：WASM 模块的摘要，先向 fit 提议（[决定 002](decisions/002-config-compatibility.zh-CN.md)）。
  - L12：如果 fit 有相应字段，从中读取 akio 的头和消息体超时。
  - L13：在配置参考的压缩部分加入 BREACH 说明。
  - L14：测试不带令牌和带 `Origin` 时的 `POST /cache/purge`。
  - L15：请 akio 安排对 akio-crypto、akio-tls、akio-http 和 akio-wasm 的外部审查。
  其余各项在别处：L1 和 L5 在控制台路线，L6 的访问列表在访问列表路线，L10 随 akio A24，L11 随 I79b。
- **完成标准**：审查的每项发现都已修复，或写明理由记为接受；上面属于 akit 的每项局限都已解决，或移到将解决它的计划中。
- **状态**：doing（2026-11-26）：各项局限已完成，审查的发现等待审查（[决定 035](decisions/035-admin-api-redacts-secrets.zh-CN.md)）。
  - 已关闭：**L2**（Admin API 按 fit 的 `secretName` 规则把内联的秘密答为 `[redacted]`，修改送回的 `[redacted]` 保留秘密）；
    **L3**（对他人开放的秘密文件发出警告；证书存储的根目录及其写入的目录收紧为 0700，重命名后同步目录）；**L4**（不在环回上明文
    发送的凭据和密钥发出警告，Kubernetes provider 的写入其日志）；**L6**（参考文档的 `forward_proxy`；没有正向代理的指南）；
    **L7**（与 fit 相同跟随链接，写明并有测试）；**L12**（fit 没有这样的字段：按现状关闭）；**L13**（`compress` 处的说明）；
    **L14**（`cache_purge_guarded`）。
  - 已移出：**L8** 和 **L9** 交给 fit（决定 002）：在决定 035 中提议 `tls.client_auth.crl_files` 和 `wasm` 中间件的
    `module_sha256`；akio-tls 已支持 CRL（`client_crls`），两者都不需要 akio。**L15** 已作为
    [A225](akio-api-requests.zh-CN.md#a225-对-akio-的密码学tlshttp-解析器和-webassembly-的外部安全审查) 向 akio 提出。
  - 剩下：外部审查的发现（尚无）。它们修复或接受后即完成。

## 1.0 之后

每条路线在开始时拆成迭代，依据 fit 中同一路线的迭代（编号见 fit 的
[开发计划](https://github.com/lesismal/fit/blob/main/docs/dev-plan.zh-CN.md)）。下表是计划的顺序；彼此没有依赖的
路线可以并行进行。

| 顺序 | 路线 | fit 的迭代 | akit 中的第一步 |
| --- | --- | --- | --- |
| 1 | 日志：文件、切割与保留 | I155–I157 | 已完成：[I81–I83](#日志文件切割与保留)，带时区的日志文件，按大小和时间切割，保留策略 |
| 2 | 访问控制列表 | I195 | [I85–I87](#访问控制列表)：列表、监听器和路由；服务与 SOCKS；Admin API |
| 3 | 控制台与加密的 store | I104、I157 的页面 | [I89–I93c](#控制台与加密的-store)：控制台的登录、服务器和页面（包括基于 I83 的 `/logs` 的“日志”页面）、带 TLS 的 Admin API、加密的 store |
| 4 | 隧道与 LLM | I105–I107, I159–I162 | [I98–I109](#隧道与-llm)：配置中的角色、链路 token、`akit run` 中的角色；基于 TCP、TLS、WebSocket 和 QUIC 的隧道链路；基于 `akio-ws` 的 LLM mesh 及其 node、hub 和 proxy；角色的页面 |
| 5 | WebRTC | I87, I108–I111 | [I110–I114](#webrtc)：配置中的角色；基于 `akio-turn` 的 TURN；基于 `akio-webrtc` 的 WHIP 和 WHEP；代理的 WHIP 和 WHEP |
| 6 | 流媒体与媒体认证 | I115–I117 | [I120–I126](#流媒体与媒体认证)：配置中的 `media_auth` 和 `streaming`、策略与 `akit media-token`、基于 `akio-media` 的流媒体角色（其媒体中心、RTMP、RTSP 和 SRT 监听器、`httpflv`、`hls`、`stream_whip` 和 `stream_whep`）、媒体页面 |
| 6 | 流媒体与媒体认证 | I115–I117 | 基于 `akio-media` 的流媒体角色；`media_auth` |
| 7 | 媒体库与频道 | I119、I131–I139 | [I140–I149](#媒体库与频道)：`media_library` 及其基于 akio-media 的 MP4 读取器的目录、`vod`、媒体 token 的密钥、签名播放 URL、频道和推送目标、加密分片、视频网站页面、控制台页面 |
| 8 | 集群管理 | I140–I150, I153 | [I130–I139c](#集群管理)：配置、成员需要什么、管理端及其成员、页面、分组、模板、带健康门槛的发布、漂移和告警、角色、NAT 之后的成员、指标和 CLI；I153 随 AI 助手路线 |
| 9 | AI 助手 | I124–I130, I152–I154 | [I160–I169](#ai-助手)：`admin.assistant` 和模块 `ai`、模型客户端、对话和读取工具、提案和审计日志、技能、问 AI 与迁移、MCP 服务器、在页面上编辑、媒体库的工具、跨集群的助手（fit 的 I153） |
| 10 | BitTorrent | I196–I210 | [I150–I159](#bittorrent)：配置中的角色、基于 `akio-bittorrent` 的 tracker 和客户端、添加种子、时间表和访问控制、`bt_stream`、发布、Admin API 和事件、页面、RSS |
| 11 | 数据同步 | I163–I194, I211–I222 | [I170–I213](#同步sync)：先做流水线核心和检查点，再按 fit 的顺序做连接器 |
| 12 | Prefork 与 NUMA | fit 中已规划 | 取消（2026-11-25）：akit 不使用 prefork，akio 已删除 `akio-prefork`。不再计划。 |
| 13 | P2P 与 VPN | I84–I103 | 待 fit 的这条路线完成后 |

### 日志：文件、切割与保留

对应 fit 的 I155–I157（[fit 的决策 034](https://github.com/lesismal/fit/blob/main/docs/decisions/034-log-files.zh-CN.md)），
分三次迭代（[决策 033](decisions/033-log-files.zh-CN.md)）。fit I157 的工作台“日志”页面等控制台路线；它的 Admin API 在这里做。

### I81 日志文件：按大小和时间切割、保留、压缩

- **做什么**：决策 033。akit-observe 的文件写入端，对应 fit 的 `logs.Files` 和 `logs.File`：每个路径一个写入端，写该路径的
  所有日志共用；1 MiB 的队列由它自己的线程写盘，超出时拒绝并计数，从不等待。在一次写入会使文件超过 `max_bytes` 之前切割（大于
  它的缓冲独占一个文件），也在 `interval` 的下一个周期里的第一次写入时切割，周期从日志时区的午夜算起，以先到者为准；切割出的文件
  名为 `<path>.<yyyy-mm-ddThh-mm-ss.mmm>`（UTC），名字被占用时加 `-N`，压缩后加 `.gz`（akio-deflate，在文件集自己的线程上，
  队列 16 个；失败时保留未压缩的文件）。打开时、每次切割后和每十分钟执行保留策略：早于 `max_age` 的、超过 `max_files` 的、再从
  最旧的删到总量不超过 `max_total_bytes`；只删除切割生成的文件名，绝不删除正在写的文件。不经由文件名处的符号链接或第二个硬链接
  写、读或删除任何文件。按 fit 的 `config.Rotate` 读取 `rotate`（默认 1 GiB、720h、1 GiB，`compress` 开启；0 关闭该项限制；
  小于 1s 的 interval，以及超过 24h 又不是整天数的，拒绝）；`access_log.rotate`：访问日志的批次原样交给写入端；重载时就地改变
  访问日志文件的切割设置和时区。
- **完成标准**：文件在 `max_bytes` 处、在某时区的每个周期边界处切割（用假时钟），每一行完整地只出现在一个文件里；按时间、数量和
  总量从最旧的开始删除，不删正在写的文件和非写入端生成的文件名；gzip 解压后正是那些行；拒绝链接和硬链接；队列满时拒绝并计数；
  `akit run` 切割访问日志，重载改变它的保留策略；配置检查；参考文档、兼容性门禁和 v1 冻结（`access_log.rotate` 标为新增）。
- **涉及**：`akit-observe`（`files`）、`akit-config`（`log`）、`akit`（`run`）、`tests/compat`、`docs/reference`。
- **fit**：`logs/file.go`、`config/rotate.go`、`observe/accesslog.go`；I155、I156。
- **状态**：done（2026-11-26）。见进度日志。

### I82 akit 自身的日志：fit 的 `log`

- **做什么**：fit 的 `log`（`level`、`levels`、`output`、`format`、`time_zone`、`rotate`、`loggers` 及其自己的 `level`、
  `output`、`format` 和 `rotate`），对应 fit 的 `logs.Root`：fit 的日志器（`server`、`admin`、`tls`、`provider`、`telemetry`、
  `access_log`、`plugin`、`fastcgi`、`engine`，fit 的其他名字也接受），低于日志器级别的消息不做格式化，按日志时区以 fit 的
  `line`、`text` 或 `json` 写出；未设置输出时 debug 和 info 写标准输出，其余写标准错误；文件经由 I81 的写入端。akit 各 crate
  关于自身的消息（证书、provider、遥测、FastCGI 的 stderr、写入端的失败）经由各自的日志器；akio 的记录（akio-log）经由
  `engine`。与访问日志共用的文件是同一个写入端；fit 的检查：未知日志器、级别设置两次、同一文件两个 `rotate` 或两个时区、未知
  时区。`akit run` 对没有 `rotate` 的文件输出给出提示。
- **完成标准**：每个日志器的每种格式都写所选时区；级别在格式化之前过滤；日志器自己的文件会切割；访问日志和某个日志器写同一路径时
  共用一个写入端且每行完整；fit 的 `logging` 示例通过门禁；配置检查；参考文档。
- **涉及**：`akit-observe`（`logger`）、`akit-config`（`log`）、`akit`、原先写标准错误的各 crate、`tests/compat`、
  `docs/reference`。
- **fit**：`logs/logs.go`、`config/log.go`；I155、I156。
- **状态**：done（2026-11-26）。见进度日志。

### I83 重载时的日志文件，以及 Admin API 的 `/logs`

- **做什么**：重载就地改变 `log` 的级别、`time_zone` 以及每个文件的 `rotate`，对应 fit 的 `Root.SetConfig`；路径或格式的
  改变提示需要重启。Admin API 的 `GET /logs`（`log` 和访问日志的每个文件输出：路径、日志器、格式、时区、填入默认值的
  `rotate`、当前文件和切割出的文件及其大小和时间（有上限）、丢弃的行数和最后的错误）、`POST /logs/rotate` 和
  `POST /logs/cleanup`（`dry_run`）；不是运行中配置的输出路径一律拒绝；在写入端的线程上执行，从不在 I/O 线程上；标为 v1 新增。
- **完成标准**：重载无需重启即改变级别、时区和保留策略；路径或格式的改变给出提示；三个端点及其上限和拒绝；参考文档。
- **涉及**：`akit-observe`、`akit-admin`、`akit`、`tests/compat/v1`、`docs/reference`。
- **fit**：`admin/logs.go`、`logs.Root.SetConfig`；I155–I157。
- **状态**：done（2026-11-26）。见进度日志。本路线完成；fit 工作台的“日志”页面等控制台路线。

### 访问控制列表

fit 的迭代 I195（见它的[开发计划](https://github.com/lesismal/fit/blob/main/docs/dev-plan.zh-CN.md)、
`access` 包和[配置参考](https://github.com/lesismal/fit/blob/main/docs/reference/config.md)）：客户端地址的
允许列表（白名单）和拒绝列表（黑名单），一个全局的 `access`，以及每个监听器、路由、服务和 Admin API 上各自的一个。
在适用的列表中，最具体且有发言权的那个说了算：路由的，然后是其监听器的，最后是全局的；服务的，然后是其监听器的，
最后是全局的；Admin API 的，然后是全局的。在接受连接时就能确定策略的，由 akio 的 accept 过滤器（A3）当场拒绝；
只有之后才能确定的（路由或服务带有自己的列表、由 PROXY 头指明客户端），则请求回答 403，或在知道服务后关闭连接。
fit 的各个角色（`streaming`、`webrtc`、`tunnel`、`llm`、`bittorrent`）和控制台的 `access` 随各自的路线实现。

### I85 访问控制列表 I：列表、监听器和路由

- **做什么**：新 crate `akit-access`，对应 fit 的 `access` 包：把内联条目和列表文件（地址和前缀、区间、eMule
  `ipfilter.dat` 行和 PeerGuardian `.p2p` 行，每个文件最多 64 MiB）编译成按地址族分开、排序并合并的区间，用二分查找；
  由适用的列表组成的策略，最具体的在前。在顶层、监听器和路由上读取 `access`，带 fit 的检查。图按 fit 的
  `compileAccess` 编译每个监听器的策略：监听器自己的列表和全局列表就是全部时，用 akio 的 accept 过滤器（A3），
  每次重载在保留的监听器上重新设置，不重新绑定；监听器的某个路由有自己的列表、或监听器接受 PROXY 头时，逐个检查 HTTP 请求，
  被拒绝的回答 `403 forbidden`。akio 的 HTTP/3 没有 accept 过滤器（A220）：它的请求逐个检查。列表文件在编译配置时读取，
  读不了的文件使配置失败，并与证书文件一起被监视（`-watch-certs`）。
- **完成标准**：移植后的 fit `access` 测试（`TestPolicyLayers`、`TestChainEmpty`、`TestDenyBeatsAllowInOneList`、
  `TestEdges`、`TestSetAgainstLinear`、`TestFiles`、`TestCompileErrors`、`TestRangeOf`、`TestParseLine`、
  `TestP2PAndDATFiles`、`TestRangesAgainstLinear`）和 `listener/access_test.go` 中 HTTP 部分（`TestAccessRefusedAtAccept`、
  `TestAccessRoute`、`TestAccessFollowsReload`、`TestAccessProxyProtocol`）在 epoll 和 io_uring 上通过，HTTP/3 逐请求拒绝；
  这些字段改为读取，用 `make v1-bless` 标记。
- **涉及**：`akit-access`（新）、`akit-config`、`akit-runtime`、`akit-listener`、`tests/compat`。
- **阅读**：akio 的 `Listener::filter`、`Engine::set_listener_filter`（ADR-099）。
- **fit**：`access`、`config`（`Access` 及其 `check`）、`runtime/graph.go`（`compileAccess`）、`listener`（I195）。
- **状态**：已完成（2026-11-26）。akit-access（[决定 034](decisions/034-access-lists.zh-CN.md)）；在顶层、监听器和路由上读取 `access`；
  由 akio 的过滤器在 accept 时决定、每次重载替换，或逐请求决定（403）；在 akio 的 A220 之前 HTTP/3 逐请求检查，此后（2026-11-27）由 akio 在其 UDP 套接字上的过滤器决定；列表文件与证书一起被监视。
  `udp` 监听器和接受 PROXY 头的 `tcp` 监听器留待 I86。见进度日志。

### I86 访问控制列表 II：服务与正向代理

- **做什么**：`services[].access`。只有一个不带 `server_names` 的服务、独占端口且不接受 PROXY 头的 `tcp` 监听器，
  在 accept 时按该服务的策略决定；服务按服务器名挑选、与 HTTP 或 SOCKS 共用端口、或接受 PROXY 头的监听器，由
  akit-l4 的入口在知道服务后决定，被拒绝的连接被关闭；`udp` 会话在打开时被拒绝（akio 还不过滤数据报，A220：
  被拒绝客户端的数据报会打开一个会话并立即关闭）；监听器之后才决定时，`socks` 正向代理在客户端发出请求时检查它，
  同 fit 的 `SOCKSAccess`。
- **完成标准**：移植后的 fit `TestAccessService` 通过（一个 `tcp` 监听器，以及一个与 HTTP 共用的，服务的列表双向覆盖全局列表），
  另有 `udp` 服务、按服务器名挑选的服务和共用端口上的 SOCKS；在 epoll 和 io_uring 上。
- **涉及**：`akit-config`、`akit-runtime`、`akit-l4`、`akit-listener`、`tests/compat`。
- **fit**：`l4/entry.go`（`SetAccess`、`CheckAccess`）、`l4/forward.go`（`NewSOCKS`）、I195。
- **状态**：已完成（2026-11-26）。`services[].access`；只有一个服务的 `tcp` 监听器在 accept 时决定，其他由 akit-l4 的入口在知道服务后决定，
  包括接受 PROXY 头的监听器；在 akio 的 A220 之前，`udp` 会话在打开时关闭，此后（2026-11-27）它们的数据报在 akio 的过滤器处丢弃；SOCKS 客户端在发出请求时检查。见进度日志。

### I87 访问控制列表 III：Admin API 与配置参考

- **做什么**：`admin.access`，在全局列表之前决定，全局列表也适用于 Admin API（及其提供的仪表盘）；在 accept 时决定，
  每次应用配置都会重新设置，尽管 `admin` 的其余部分需要重启；Admin API 在 Unix 套接字上时拒绝它，因为其对端没有地址、
  从不检查。配置参考中关于访问控制列表的一章，取自 fit 的 `schema/doc/access.md`：列表如何组合、各自在哪里决定、
  列表文件的格式、使用 ACME 的 HTTP-01 和 TLS-ALPN-01 时允许列表必须放行 CA 的验证服务器。决定 034 记录 akit 与 fit
  决定位置不同的地方。
- **完成标准**：移植后的 fit `admin/access_test.go`（`TestAdminAccess`、`TestAdminAccessFile`、`TestAdminAccessUnixSocket`）
  通过；配置参考中的示例通过 `akit validate`。
- **涉及**：`akit-config`、`akit-admin`、`akit`、`docs/reference`、`docs/decisions`。
- **fit**：`admin/server.go`（`accessListener`）、`admin/configs.go`（`setAccess`）、`config/validate.go`、
  `schema/doc/access.md`。
- **状态**：已完成（2026-11-26）。`admin.access` 在 accept 时决定，每次应用配置都重新设置；在 Unix 套接字上被拒绝；配置参考的这一章、
  Admin API 指南和决定 034 涵盖整条路线。各角色和控制台的 `access` 随各自的路线实现。见进度日志。

### 控制台与加密的 store

fit 的 I104（[fit 的决定 027](https://github.com/lesismal/fit/blob/main/docs/decisions/027-console-and-store.zh-CN.md)、
其[控制台指南](https://github.com/lesismal/fit/blob/main/docs/console.zh-CN.md)）以及其 I157 中工作台的“日志”页面（基于
I83 的 `/logs`），分六次迭代（[决定 036](decisions/036-console.zh-CN.md)），I94 由 I92 拆出，I93b 和 I93c 由 I93 拆出。`admin.console` 是一个独立的服务器，与
Admin API 并列，在自己的登录之后于进程内调用 Admin API 的端点；它按 fit 发布时的原样提供 fit 的工作台页面。`admin.store`
以 fit 的 `fitstore` 格式密封保存配置。威胁模型的 L1（Admin API 没有 TLS、不能远程访问）由带 TLS 的控制台（I90）和带 TLS
的 Admin API（I92）关闭；L5（密钥未加密存放）在这里重新审视，仍为接受：fit 的 store 保存配置和控制台用户，不保存证书存储，
而 akit 与 fit 共用证书存储（I62）。控制台不需要 store：没有 store 时，它像 Admin API 一样修改运行中的配置，修改密码被拒绝。

### I89 控制台 I：`admin.console` 及其登录

- **做什么**：按 fit 的 `config.Console` 读取 `admin.console`：`address`（127.0.0.1:2020）、`cert_file` 和 `key_file`
  （成对出现；非回环地址两者都需要）、`users`（至少一个，每个有 `username` 和 bcrypt 的 `password_hash`，名字不重复）、
  `session_timeout`（30m）、`session_lifetime`（12h）、`max_sessions`（64）、`max_conns`（32）、`access`（I85 的列表）；
  `mptcp` 以“尚不支持”拒绝。只有 `admin`、没有监听器和路由的配置是有效的，同 fit 只有控制台的配置。登录同 fit 的 `login`
  包：不是用户的名字用一个假哈希检查，最多同时检查两个；一个地址（IPv6 按 /64）15 分钟内失败 5 次即锁定 15 分钟，之后每次
  再被锁定时长加倍，最长一小时，一个地址同一时间只检查一个，最多记录 4,096 个地址；一个用户连续失败 10 次后，其检查从
  2 秒起被延缓，加倍，最长 5 分钟；会话为 32 个随机字节，按其 SHA-256 保存，空闲 `session_timeout`、总计 `session_lifetime`、
  登出时，或超过 `max_sessions` 时最旧的一个被结束；每个会话一个 CSRF 令牌，以常数时间比较。`akit hash-password`
  （`-cost`，10）：标准输入第一行的 bcrypt 哈希，从终端读取时询问两次。
- **完成标准**：移植后的 fit `login` 测试通过，使用假时钟（`TestKey`、`TestCheck`、`TestSessions`、`TestLockout`、
  `TestAdmitOneAtATime`、`TestAdmitAttack`、`TestAdmitFullTable`、`TestUserBackoff`、`TestUserBackoffQuiet`、
  `TestAddressBackoff`、`TestAdmitForgetsQuiet`、`TestEndUnknown`、`TestCookieName`、`TestUsersAndPasswords`、
  `TestEndUserSessions`）；配置检查同 fit 的 `checkConsole`；`hash-password` 产生可验证的哈希；字段用 `make v1-bless` 标记。
- **涉及**：`akit-config`、`akit-admin`（`console/login`）、`akit`（`hash-password`）、`tests/compat`、`docs/reference`。
- **fit**：`config/config.go`（`Console`）、`config/validate.go`（`checkConsole`）、`login`、`cli`（`hash-password`）；I104。
- **状态**：已完成（2026-11-26）。在 akio 的 A233 之前终端回显保持开启；此后（2026-11-27）与 fit 相同，使用原始模式并为每个字符显示一个 `*`。见进度日志。

### I90 控制台 II：控制台的服务器

- **做什么**：控制台运行在自己的 akio 引擎上，一个 I/O 线程，同 Admin API（决定 006），HTTP/1.1，用 `cert_file` 和
  `key_file` 提供 TLS（TLS 1.2 及以上）；`max_conns` 在 accept 时限制；`admin.console.access`、再是全局 `access`，在 accept
  时决定，每次应用配置都重新设置，尽管 `admin.console` 的其余部分需要重启。fit 的端点：`POST /api/login`（JSON，最多
  4 KiB；在自己的有界池上检查，1 个线程、16 个等待，超出 503；锁定时 429，带 `Retry-After` 和 `retry_after`）、
  `POST /api/logout`、`GET /api/session`、`GET /api/workbench`（用户和模块 `admin`）、`/api/m/admin/<path>`：Admin API
  的端点，在进程内调用，用会话代替令牌，所应用的配置来源为 `console`；`GET /api/m/admin/users`、
  `POST /api/m/admin/account/password` 和 `POST /api/m/admin/users/password`（没有 store 时 409：I93）。会话的 cookie
  （`fit_console_<端口>`，`HttpOnly`、`SameSite=Strict`，TLS 上 `Secure`；自 I97 起为 `akit_console_<端口>`），除读取外每个
  请求带 `X-Fit-Csrf`（自 I97 起为 `X-Akit-Csrf`），`Origin`
  不是控制台自己的则拒绝，fit 的响应头（Content-Security-Policy、`X-Frame-Options`、`Referrer-Policy`、`nosniff`、TLS 上的
  HSTS、API 上的 `Cache-Control: no-store`）。`admin` 日志记录器：谁从哪里登录、每次失败、每次登出、每个用户的每次修改及其
  应用的版本。`akit run` 与 Admin API 一起启动它。
- **完成标准**：移植后的 fit `admin/console_test.go`（`TestConsoleLoginAndEdit`、`TestConsoleLoginRefused`、
  `TestConsoleSessions`、`TestConsoleFailureTableBounded`）和 `app/console` 测试中既不需要页面也不需要 store 的用例
  （`TestConsoleTLS`、`TestConsoleLoginQueue`、CSRF、其他来源、响应头）通过；accept 时及重载后的访问控制；通过控制台修改的
  配置运行并被记录；在 epoll 和 io_uring 上。
- **涉及**：`akit-admin`（`console`）、`akit`（`run`）、`docs/guides`。
- **阅读**：akio 的 `Pool`（A117）、`Context::req_mut`、`Detached`。
- **fit**：`app/console`、`admin/console.go`、`login`；I104。
- **状态**：已完成（2026-11-26）。在 akio 的 A232 之前连接像 Admin API 的那样受限，此后（2026-11-27）按 fit 的规则。见进度日志。

### I91 控制台 III：页面

- **做什么**：fit 的工作台（`app/workbench/web`，Apache-2.0，纯 HTML、CSS 和 JavaScript，没有构建步骤）在兼容性门禁固定的
  fit 提交上由脚本原样复制，连同其许可证，编进 akit，像 fit 嵌入它那样从内存提供（[决定 036](decisions/036-console.zh-CN.md)）；
  `GET /api/m/admin/schema` 为门禁固定的 fit `fit.schema.json`。原文编辑器和导入导出页面，作为控制台调用的 Admin API 端点：
  `POST /config/render` 和 `POST /config/parse`（`.conf`、`.yaml`、`.json`）、`PUT /config/text`（`?members=`）、
  `POST /config/export` 和 `POST /config/import` 的文本格式（`store` 格式等 I93）；标记为 v1 新增。fit I157 的“日志”页面
  通过 I83 的 `/logs`、`/logs/rotate` 和 `/logs/cleanup` 工作，每个操作记入 `admin` 日志记录器。
- **完成标准**：页面在浏览器中加载、登录、读取并保存配置（一次表单编辑、JSON 页面、一个 `.conf` 标签页）、回滚一个版本，
  并列出、切割和清理日志文件；移植后的 fit `admin/text_test.go`（`TestTextRenderParse`、`TestTextParseErrors`、
  `TestTextPartSave`、`TestTextWholeConfig`）和 `transfer_test.go` 中文本格式的用例通过；提供的文件与 fit 的逐字节相同。
- **涉及**：`akit-admin`（`console`、`text`）、`tools`、`tests/compat/v1`、`docs/guides`。
- **fit**：`app/workbench`、`admin/check.go`（`renderText`、`parseText`、`putText`）、`admin/transfer.go`；I104、I157。
- **状态**：已完成（2026-11-26）。页面即 fit 的，带 akit 尚不运行的功能的菜单（决定 036）；在 I97 之前原样提供，I97 把其中
  fit 的名字改了名（决定 037）。见进度日志。

### I92 非回环地址上带 TLS 的 Admin API

- **做什么**：`admin.cert_file`、`key_file` 和 `client_ca_file`，同 fit 的 `checkAdminAddress`：API 通过 TLS（1.2 及以上）
  提供，要求客户端证书并用 `client_ca_file` 验证；非回环地址在有令牌和 TLS 时允许，没有时拒绝；Unix 套接字上三者都不允许。
  关闭威胁模型的 L1。
- **完成标准**：移植后的 fit `admin/tls_test.go` 通过（`TestTLS`、`TestTLSClientCA`、`TestTLSStartErrors`；`TestTLSReload`
  移到 I94），以及非回环地址有无令牌两种情况；字段用 `make v1-bless` 标记。
- **涉及**：`akit-config`、`akit-admin`、`docs/reference`、`docs/security`。
- **fit**：`admin/server.go`、`admin/tls.go`、`config/validate.go`（`checkAdminAddress`）。
- **状态**：已完成（2026-11-26）。证书文件在 akit 启动时读取；文件变化时重新读取是 I94。见进度日志。

### I93 加密的 store I：格式、`admin.store` 和 `akit store`

- **做什么**：逐字节移植 fit 的 `admin/store`，即 `akit_admin::store`：`fitstore` 格式（59 字节的头、Argon2id 的参数和盐、以
  XChaCha20-Poly1305 密封的内容，头为其附加数据；读取版本 1 到 3，fit 存放在其中的 sections 原样保留；限制文件及导入的文件可要求的
  Argon2id 代价），每次写入用新的 nonce 密封，0600、同步、重命名，导出用自己的密码密封；按 fit 的方式读取并检查 `admin.store`
  （`path`，`password`、`password_file`、`password_env` 恰好一个）；`akit store export` 和 `akit store import`，同 fit 的 `fit store`。
- **完成标准**：移植后的 fit `admin/store` 测试通过；fit 写的 store（各个版本、fit 自己的 Argon2id 参数、导出文件）能在 akit 中打开，
  akit 写的能在 fit 中打开，两者都用 fit 自己的代码检查；`store export` 和 `import` 往返一致。
- **涉及**：`akit-admin`（`store`）、`akit-config`、`akit`（`store`）、`tests/compat`、`docs`。
- **阅读**：akio-crypto 的 `kdf::argon2id`（[A230](akio-api-requests.zh-CN.md#a230-akio-crypto-中的-argon2id)）和
  `chacha::XChaCha20Poly1305`（[A231](akio-api-requests.zh-CN.md#a231-akio-crypto-中的-xchacha20-poly1305)）。
- **fit**：`admin/store`、`cli/store.go`、`config`（`Store`、`checkStore`）；I104。
- **状态**：已完成（2026-11-27），拆分出 I93b 和 I93c：在 I93b 把配置保存在 store 中之前，`akit run` 拒绝 `admin.store`。见进度日志。

### I93b 加密的 store II：`akit run` 把配置保存在其中

- **做什么**：同 fit 的 `cli/run.go`、`admin/bootstrap.go` 和 `admin/configs.go`：store 作为 akit 运行所依据的基础配置，每次启动时合并
  到配置文件之上（其值优先）并写回，不存在时由配置文件播种；`admin` 取自引导文件，从不保存、显示，有 store 时也不从发来的配置中
  取；每个应用的配置（Admin API、控制台、回滚、SIGHUP、provider 的基础配置）写入其中，写不进去的仍然应用并说明未保存；SIGHUP
  重新读取它；有 store 时拒绝 `-watch`；控制台的密码修改（`POST /api/m/admin/account/password`、`/users/password`，没有 store 时回答
  409）保存在其中，其用户覆盖引导文件中的；Admin API 的 `/config/export` 和 `/config/import` 支持 `store` 格式（自己的密码或正在运行的
  store 的密钥，导入按 fit 的 `Unseal` 限制）。密钥在启动时于控制线程上派生一次；写入在控制线程上。
- **完成标准**：移植后的 fit `cli` store 测试和 `admin` 的 store、transfer 测试通过；在控制台中修改的配置运行、存入 store 并在重启后
  仍在；错误的密码或改动一个字节使 akit 无法启动。
- **涉及**：`akit-admin`（`configs`、`console`、`server`）、`akit`（`run`）、`docs`。
- **fit**：`cli/run.go`、`cli/store.go`、`admin/bootstrap.go`、`admin/configs.go`、`admin/transfer.go`、`admin/console.go`；I104。
- **状态**：已完成（2026-11-27），与 I93c 一起。Admin API 的 `store` 导出和导入的密钥派生在其线程池上进行，一次一个，带自己密码的导出
  也一样（fit 只限制导入）；密码修改在控制台的登录池上做哈希并保存。fit 的 `TestStoreCommand` 中 `{"listeners": []}` 的用例未移植：
  akit 接受空的监听器列表。除了由 fit 的代码写入和读取 store（`tests/fitstore`）之外，`AKIT_FIT_BIN` 指定 fit 的二进制时，fit 和
  akit 轮流从同一个 store 运行。见进度日志。

### I93c 加密的 store III：`akit run -admin` 和配置旁边的 store

- **做什么**：同 fit 对其决定 027 的 2026-11-04 修改：`-c` 指定一个 `.store` 文件时用它作为 store；没有 `admin.store` 时，配置文件旁边的
  store（`site.yaml` 对应 `site.store`）存在后即使用，其密码来自环境变量或旁边的密钥文件（`<store>.key`，两者都不存在时生成，0600 且
  随机）；`akit run -admin`：配置省略时补上 `admin` 和 `admin.console` 及其默认值，配置保存在 store 中，没有控制台用户时添加用户
  `admin`，临时密码为 `admin`，须在 `-timeout` 内修改，使用它的会话只能修改密码。
- **完成标准**：移植后的 fit `run -admin` 测试通过。
- **涉及**：`akit`（`run`、`store`）、`akit-admin`（`console`）、`docs`。
- **fit**：`cli/run.go`、`cli/store.go`、`admin/bootstrap.go`（`WithDefaultConsole`）；I104。
- **状态**：已完成（2026-11-27），与 I93b 一起。fit 的名字按决定 037 改名：`AKIT_STORE_PASSWORD`，没有配置文件时为 `akit.store`；
  密钥文件 `<store>.key` 同 fit，使 fit 和 akit 共用一个 store 及其密钥。见进度日志。

### I94 文件变化时重新读取 Admin API 和控制台的证书

- **做什么**：同 fit 的 `admin/tls.go`：`admin.cert_file`、`key_file`、`client_ca_file` 和 `admin.console.cert_file`、`key_file`
  的文件变化时重新读取（`-watch-certs`，akit 的证书监视器），新证书无需重启就提供给新连接，加载失败的文件记入日志并保留旧证书。
- **完成标准**：移植后的 fit `TestTLSReload` 对 API 和控制台都通过。
- **涉及**：`akit-admin`、`akit`（`run`）。
- **fit**：`admin/tls.go`。
- **状态**：已完成（2026-11-27），先于 I93 完成，I94 不需要它。文件在控制线程上查看
  （`-watch-certs`，每个 `-watch-interval`，以及 SIGHUP），而不是像 fit 那样在握手时查看（规则 1）；控制台的证书也会重新
  读取，fit 的不会。见进度日志。

### akit 的名字

不是 fit 的路线：维护者决定 akit 对外的名字是 akit 自己的（[决定 037](decisions/037-akit-names.zh-CN.md)），在 akit 首次发布之前。

### I97 akit 的名字

- **做什么**：对外凡写 "fit" 的名字都改为 "akit"，不保留别名：Admin API 的 `Akit-Config-Version` 和 `Akit-Dry-Run`、
  `Akit-Error` trailer、控制台的 `akit_console_<端口>` 和 `X-Akit-Csrf`、导出的 `akit-*` 文件名、指标 `akit_*`、OTLP 的
  scope 和 span 属性、`Cache-Status` 的 `akit`、WebAssembly ABI（`akit_on_request`、模块 `akit`）、以网关命名的九个默认值、
  Ingress 注解 `akit.lesismal.github.io/*`、`jwt` 的 realm、默认配置文件 `akit.json`、`adapt` 的格式名 `akit`。控制台的页面由
  `tools/console-pages.py` 的确定性改名列表改名，由 `make compat-check` 检查；WebAssembly 测试插件由 fit 的插件把 ABI 的名字改名
  后重新构建（`tools/plugin-guest.sh`）；重写 v1 基线；更新所有文档。
- **完成标准**：没有对外名字写着 "fit"（决定 037 的报告中的 grep）；fit 的名字被拒绝（fit 构建的插件、旧的请求头和 cookie
  不被读取）；页面在浏览器中对 akit 的服务器正常工作；门禁、v1 检查和整个工作区在 macOS、epoll 和 io_uring 上通过。
- **涉及**：每个带名字的 crate、`tools`、`tests/compat/v1`、`bench`、`deploy`、`docs`。
- **状态**：已完成（2026-11-26）。见进度日志。

### 隧道与 LLM

fit 的 I105–I107 和 I159–I162（其[隧道](https://github.com/lesismal/fit/blob/main/docs/tunnel.zh-CN.md)和
[LLM](https://github.com/lesismal/fit/blob/main/docs/llm.zh-CN.md)指南、其决定 028 和 035，以及其包 `tunnel`、`llm`、
`internal/linktoken`、`config/tunnel.go` 和 `config/llm.go`），分十二次迭代（[决定 038](decisions/038-tunnel-and-llm.zh-CN.md)）。
配置中的六个角色：`tunnel.hub`、`tunnel.node` 和 `tunnel.proxy` 经由 hub 访问 NAT 之后的 TCP 服务；`llm.hub`、`llm.node`
和 `llm.proxy` 在多台机器之间共享 AI 模型，并向 agent 提供它们的 API。它们运行在监听器的 akio 引擎上，与网关的路由并列，
或者没有路由，基于 akio 的 TCP、TLS、WebSocket（`akio-ws`）、QUIC（`akio-quic`）和 HTTP 客户端。akit 对外显示的名字都是
akit 的（决定 037：token `akitt1.`、`X-Akit-Node`、akit 写的文件）；线上协议的常量（ALPN、HKDF 和 HMAC 标签、方法名）沿用
fit 的，使 akit 的角色能与 fit 的角色互连（决定 038）。

### I98 隧道与 LLM I：配置中的 `tunnel` 和 `llm`

- **做什么**：六个成员与其余配置一样严格读取，字段、默认值、范围和检查与 fit 的相同（`config/tunnel.go`、`config/llm.go`）：
  hub 的 `listeners`、`quic`、`console_socket` 和各项上限；node 和 proxy 的 `hubs` 及其端点（`tls://`、`wss://`、`quic://`、
  `tcp://`、`ws://`；拒绝查询、片段或用户信息）、`pin`（旧名 `quic_pin` 读取时给出警告）、`ca_file` 和 `quic_insecure`；
  `services`、`forwards` 和 `web_proxies`；LLM 角色的 `id`、`name`、`listen`、`peers`、`limits`、`tokens`，node 的
  `models`、`settings` 和 `proxy`，proxy 的 `api` 和 `api_keys`；每个角色的 `access` 和 `console`。按 fit 的 I160 在非回环地址上
  要求 TLS：拒绝非回环地址上没有 `body_password` 的 `tcp` 或 `ws` 监听器或端点、非回环地址上没有它的 `quic_insecure`、
  非回环地址上没有 TLS 的 LLM 监听器或对端。在角色由其迭代运行之前，`akit run` 拒绝带该角色的配置。
- **完成标准**：移植后的 fit `config/tunnel_test.go`、`llm_test.go` 和 `roles_test.go` 用例通过；fit-examples 的 `tunnel-*` 和
  `llm-*` 通过门禁；配置参考列出每个字段；v1 冻结把它们标为新增。
- **涉及**：`akit-config`（`tunnel`、`llm`）、`akit`、`tests/compat`、`docs/reference`。
- **fit**：`config/tunnel.go`、`config/llm.go`、`config/linktoken.go`；I105、I159、I160。
- **状态**：已完成（2026-11-27）。见进度日志。

### I99 链路 token

- **做什么**：fit 的决定 035，同 `internal/linktoken`，放在新 crate `akit-roles` 中：token `akitt1.<id>.<secret>`（16 位
  十六进制数字，256 个随机位），其 client、stored、server 和 body 密钥，拨号方和监听方基于包含双方 nonce 和方向的记录的
  证明；监听方的 token 登记表（成员绑定到其首次注册所用的 token、过期、最后使用、使用每个 token 的链路，最多 1,024 个
  token、每个 token 256 个成员）；页面、Admin API 和 CLI 共用的管理（签发、修改过期时间、撤销、绑定），作为对成员 token
  列表的编辑。Admin API 的 `/tokens` 和 `akit token` 随运行角色的宿主一起实现（I100）。
- **完成标准**：移植后的 fit `linktoken_test.go` 通过，fit 自己的测试向量逐字节一致（fit token 的 secret 得出相同的哈希、
  body 密钥和证明）。
- **涉及**：`akit-roles`（新，`linktoken`）。
- **fit**：`internal/linktoken`；I159。
- **状态**：已完成（2026-11-27）。见进度日志。

### I100 `akit run` 中的角色

- **做什么**：同 fit 的 `app`（I105）：一个宿主，在每次应用配置时于监听器之后启动、迁移和停止每个角色，角色失败只是警告；
  角色的绑定加在监听器的 akio 引擎上（角色不另建引擎），每次应用都重新设置其 `access`；一个地址，一个服务器（fit 的 I162）：
  配置监听的每个地址（包括各角色的）规范化后统一检查一次，两者中后出现的被拒绝，并指出先出现的那个。Admin API 的
  `GET /tokens`、`GET` 和 `POST /tokens/{成员}`、`PATCH` 和 `DELETE /tokens/{成员}/{id}`（fit 的 `admin/tokens.go`），每个修改
  都是对成员的一次编辑，像任何配置一样应用并记录到 `admin` 日志器；以及调用它们的 `akit token create|list|expiry|revoke`
  （fit 的 `cli/token.go`）。
- **完成标准**：配置能启动、迁移和停止角色（测试中用一个占位角色）；角色失败是警告，网关照常运行；fit 的 `bindings_test.go`
  中的冲突被拒绝；通过 Admin API 和 CLI 签发、列出、修改和撤销 token，token 只显示一次，只保存其哈希；v1 冻结把这些端点
  标为新增。
- **涉及**：`akit-roles`、`akit-config`、`akit-admin`、`akit`、`tests/compat/v1`。
- **fit**：`app/app.go`、`config/bindings.go`、`internal/bindcheck`、`admin/tokens.go`、`cli/token.go`；I105、I159、I162。
- **状态**：已完成（2026-11-27）。见进度日志。

### I101 隧道 I：TCP 上的链路、注册和隧道

- **做什么**：fit 的链路协议（`tunnel/internal/proto`、`link`、`bodycrypt`），逐字节一致：帧、版本 3 和 4 的 hello、用 token
  和已弃用的共享密码注册（双向证明）、`body_password` 密封的帧；hub（对端、链路、把隧道路由到它指定的 node 并转发其帧）、
  node（其 `services`，它只拨这些地址）和 proxy（`forwards`，每个一个本地监听器，隧道分布在其 hub 上）；每条隧道 4 MiB 的窗口，
  两端 TCP 上用 `hold_reads` 和 `on_drain`，由 hub 检查；各角色的上限和超时。基于 `tcp://`。
- **完成标准**：移植后的 fit `tunnel/e2e_test.go` 中基于 TCP 的用例通过（大量传输、慢服务和慢 proxy、中途断开、密封和明文、
  每种角色的 token、成员 ID 绑定到其 token、伪造或重放的证明被拒绝）。
- **涉及**：`akit-tunnel`（新）、`akit`。
- **fit**：`tunnel/hub`、`tunnel/node`、`tunnel/proxy`、`tunnel/internal/{proto,link,bodycrypt,tunnel,uplink,common}`；I106、I159。
- **状态**：已完成（2026-11-27）。见进度日志。

### I102 隧道 II：TLS 链路和 hub 的证书

- **做什么**：`tls://` 链路（akio-tls，TLS 1.3，ALPN `fit-tunnel`，不恢复会话）；hub 每个监听器的证书（`cert_file` 和 `key_file`，
  在应用成员时读取），或它自己的自签名证书，只生成一次并保存在配置旁（`akit.tunnel.hub.pem`，0600），或在 `quic.cert` 和
  `quic.key` 中给出，其指纹写入日志；node 或 proxy 的 `pin`、`ca_file` 或系统根证书，交给拨号，从不从地址中读取。pin 在握手完成
  之后、链路发送任何字节之前检查（akio API 请求 A235 要求 akio-tls 在握手中检查固定的证书）。
- **完成标准**：基于 TLS 的端到端测试在 pin 和 `ca_file` 下通过；错误的 pin 打开不了任何东西；重新启动的 hub 保持其指纹；
  fit 的 hub 与 akit 的 node 和 proxy、以及反过来，用 pin 经 TLS 互连。
- **涉及**：`akit-tunnel`（`tls`、`hub`、`uplink`、`link`）。
- **fit**：`tunnel/internal/transport/tls.go`、`internal/certpin`；I106、I160。
- **状态**：已完成（2026-11-27）。见进度日志。

### I102b 隧道 II b：QUIC 链路

- **做什么**：`quic://` 链路（运行时绑定在监听器引擎上的 UDP 套接字上的 akio-quic，ALPN `fit-tunnel`，每个连接一条双向流，
  以 fit 的版本字节开头，`idle_timeout` 和 `keep_alive`，hub 的链路数和握手数限制其连接数）；流的发送缓冲即链路的高水位，
  超出的部分由链路的 wire 排队至多 24 MiB，在 akio-quic 的 `on_stream_writable` 时发出；`quic_insecure`；pin 的检查与
  TLS 链路相同（A235）。
- **完成标准**：基于 QUIC 的端到端测试通过（pin、`quic_insecure`、错误的 pin 打不开任何隧道、超过流缓冲的传输、同时多条隧道）；
  fit 的 hub 与 akit 的 node 和 proxy、以及反过来，用 pin 通过 QUIC 互连。
- **涉及**：`akit-tunnel`（`quic`、`hub`、`uplink`）。
- **fit**：`tunnel/internal/transport/quic`；I106、I160。
- **状态**：已完成（2026-11-27）。见进度日志。

### I102c 隧道 II c：WebSocket 链路

- **做什么**：`wss://` 和 `ws://` 链路（akio-ws：hub 默认路径 `/tunnel`，其他路径回 404，握手限 10 秒，链路的字节放在每条至多
  1 MiB 的二进制消息中）。
- **等待**：akio API 请求 A236（压住 WebSocket 的读取、得知其发送队列排空）：没有它们，WebSocket 链路既压不住对端，也无法让
  喂给它的一方恢复（规则 8 和 9）。已完成（akio `6151f5c5`）。
- **完成标准**：基于 WebSocket 和 TLS 上的 WebSocket 的端到端测试通过，并能与 fit 的 hub、node 和 proxy 互连。
- **涉及**：`akit-tunnel`。
- **fit**：`tunnel/internal/transport/ws`；I106、I160。
- **状态**：done（2026-11-27）。见进度日志。hub 的 QUIC 握手限制和监听器证书的重新读取移到 I102d。

### I102d 隧道 II d：hub 的 QUIC 握手限制；证书重新读取

- **做什么**：hub 的 QUIC 握手限制（`handshake_timeout`、`max_handshakes`，超过一半时用 Retry，同 fit），akio-quic 的服务端尚不
  支持（需写一个请求：它的 Retry 由自己在负载下决定，握手由空闲超时约束）；监听器的证书（以及 hub 自己的）在文件变化时重新读取。
- **完成标准**：停滞的 QUIC 握手在 `handshake_timeout` 时关闭；超过 `max_handshakes` 一半时要求新对端 Retry；监听器续期的证书
  无需重启即可生效。
- **涉及**：`akit-tunnel`；akio-quic。
- **fit**：`tunnel/internal/transport/quic`、`tunnel/hub`；I160。
- **状态**：done（2026-11-27）。见进度日志。hub 的 QUIC 监听器基于 akio 的 A245（`handshake_timeout`、`max_handshakes`）；隧道
  hub 监听器的证书重新读取（`tls`、`wss`、`quic`，以及 hub 自己保存的文件）。LLM mesh 监听器证书的重新读取留给 LLM 路线，因为另一
  改动正在编辑其角色（待审决定第 44 行）。

### I103 隧道 III：hub 的调用和状态、token 过期

- **做什么**：hub 的调用（查询 node、在 `allow_hub_services` 允许时设置其服务、踢掉对端、关闭隧道）及其状态，按 fit 的页面读取的
  样子，通过角色交给其页面的句柄（`Role::api`、`akit_tunnel::hub::HubApi`）；token 过期时在过期时刻关闭其链路，吊销时立即关闭；
  `password_peers`。
- **完成标准**：移植的 fit hub 和 token 测试通过（过期、列出使用共享密码的对端）；这些调用对连到 hub 的 node 和 proxy 生效。
- **涉及**：`akit-tunnel`、`akit-roles`。
- **fit**：`tunnel/hub/api.go`、`hub.go` 中的调用。
- **状态**：done（2026-11-27）。见进度日志。控制台套接字和 web 代理移到 I103b。

### I103b 隧道 III b：控制台套接字和 web 代理

- **做什么**：hub 的 `console_socket`（其加密的 WebSocket，fit 的 `wscrypt`：PBKDF2、HKDF、每个方向的 AES-GCM；`max_conns`，来自
  同一地址的未证明连接至多四分之一，10 秒内证明；每个 WebSocket 对应一条到 hub 控制台的 TCP 连接，双向调节）和 proxy 的
  `web_proxies`（一个本地监听器，每条连接对应一个到 hub 套接字的 WebSocket）。
- **完成标准**：移植的 fit `socket_test.go` 和 `webproxy_test.go` 通过；web 代理经 hub 的套接字提供 hub 的控制台，双向对照 fit 的
  hub 和 proxy。
- **涉及**：`akit-tunnel`。
- **fit**：`tunnel/hub/socket.go`、`tunnel/proxy/webproxy.go`、`tunnel/internal/wscrypt`。套接字承载的控制台是 hub 的页面（I109）。
- **状态**：done（2026-11-27）。见进度日志。在 I109 提供套接字承载的 hub 页面之前，`akit run` 拒绝各角色的 `console`，因而也
  拒绝 hub 的 `console_socket`。

### I104 LLM I：网状链路（mesh）

- **做什么**：fit 的 `llm/internal/wire` 和 `mesh`：帧（类型、标志、1 KiB 起 gzip、最大 16 MiB）、会话（奇偶流 ID）、请求、
  按序的推送（最多 1,024 个排队）、每个方向 256 KiB 窗口的流；用 token 或角色密码的握手，双方都给出证明；hello 和角色规则；
  按对端 ID 的连接池、拨号退避、心跳、慢超时和排空；基于 akio-ws，回环上用 `ws://`，带 `pin` 或 `ca_file` 时用 `wss://`；
  最多 256 条未认证链路，单个地址 16 条。
- **等待**：akio API 请求 A236，与 I102c 相同：网格的链路是 WebSocket（自 `6151f5c5` 起已在 akio 的 main 上并被锁定）。
- **完成标准**：移植后的 fit `wire` 和 `mesh` 测试通过（信用、慢读者只阻塞自己的流、取消、空闲、ping 和慢超时、排空、hello
  拒绝、token 和密码）。
- **涉及**：`akit-llm`（新）。
- **fit**：`llm/internal/wire`、`llm/internal/mesh`、`llm/internal/role`；I107、I159、I160。
- **状态**：done（2026-11-27）。见进度日志。留给各角色的迭代：证书文件变化时重新读取监听器的证书（随 I108 完成，决定 44），以及
  `self_signed`（由角色生成，I105–I107）；供页面使用的 `/mesh/*` 方法（I109）。

### I105 LLM II：node

- **做什么**：`models` 及其状态（`disabled`、`error`、`ready`），每 60 秒检查一次（`error` 时 15 秒），基于 akio 异步 HTTP 客户端
  的 `/node/proxy`：每种 API 的 URL、密钥头、发往上游的头和查询参数、在 JSON 正文或表单中设置 `upstream`、在流的信用下双向
  流式传输正文、`connect_timeout`、`first_byte_timeout`、`idle_timeout` 和 `timeout`；推送 node 的信息（间隔 200 毫秒，带序号）。
- **完成标准**：移植后的 fit `llm/node` 代理和模型测试针对每种 API 的模拟上游通过（流式事件、慢的和中途断开的上游、大正文、
  模型改名）。
- **涉及**：`akit-llm`。
- **fit**：`llm/node/{node,models,proxy,push}.go`、`llm/internal/model`。
- **状态**：done（2026-11-27）。见进度日志。node 的管理方法（由其页面或 hub 保存、删除和检查模型，其资料、设置和上游上限）属于
  I108 和 I109；其信息中的硬件属于 I108。

### I106 LLM III：hub

- **做什么**：node 表（`max_nodes`，遗忘离线最久的）、其在线 node 的模型推送给 proxy、`/hub/proxy` 选择负载最低的 node 并在
  每个流的信用下转发帧（响应头之前最多 3 个 node）、带上限的 node 列表；供页面使用的 `/hub/node/call` 和 `/hub/node/stream`。
- **完成标准**：移植后的 fit `llm/hub` 测试通过；一次端到端调用 agent → proxy → hub → node → 模拟上游双向流式传输。
- **涉及**：`akit-llm`。
- **fit**：`llm/hub`。
- **状态**：done（2026-11-27），`/hub/node/call`、`/hub/node/stream` 和 node 列表的 4 MiB 上限除外，拆分为 I106b。见进度日志。

### I106b LLM III b：hub 供页面使用的调用

- **做什么**：`/hub/nodes`、`/hub/node/call` 和 `/hub/node/stream`（在 node 允许 hub 管理时转发其管理方法）、hub 的设置方法；
  node 列表以 4 MiB 为上限，先略去离线的 node；路由计数（`mesh.Routes`）和 `/mesh/status`。
- **完成标准**：移植后的 fit `llm/hub` 中 node 调用和列表上限的测试通过。
- **涉及**：`akit-llm`。
- **fit**：`llm/hub/{manage,nodelist}.go`、`llm/internal/mesh/routes.go`。
- **状态**：done（2026-11-27）。见进度日志。角色的其他 `/mesh/*` 方法（peers、dial、listen、limits）属于 I109。

### I107 LLM IV：proxy

- **做什么**：`api.address` 上供 agent 使用的 API（独立的绑定，非回环地址上需要 TLS）：OpenAI、Anthropic、Gemini、Ollama 和
  Cohere 的路径、模型列表、API key（`ah-`，只保存 SHA-256，常数时间比较）、先直连 node 再经 hub 的路由（响应头之前最多 4 条）、
  `X-Akit-Node`、每种 API 的错误格式和状态码、`max_conns`、`max_inflight`、`max_body_bytes` 和各项超时。
- **完成标准**：移植后的 fit `llm/proxy` 和 `llm/e2e` 测试通过。
- **涉及**：`akit-llm`、`akit`。
- **fit**：`llm/proxy`、`llm/e2e`。
- **状态**：done（2026-11-27）。见进度日志。proxy 页面的方法（创建和删除 key、其 API 设置、其统计）属于 I109。

### I108 LLM V：node 的管理

- **做什么**：每隔 `refresh_interval` 读取硬件，在小线程池（2 个运行、16 个等待）上读取 GPU 状态；固定的动作和 GPU 设置作为
  作业运行（8 个运行、保留 200 个、每个保留 1 MiB 输出，超过 `job_timeout` 杀掉进程组），从不运行调用方的命令，从不经过 shell；
  页面以及在 `allow_hub_manage` 下 hub 可以调用的方法。
- **完成标准**：移植后的 fit `llm/node` 动作、作业和 GPU 测试在 Linux 和 macOS 上通过。
- **涉及**：`akit-llm`。
- **fit**：`llm/node/{actions,jobs,exec,gpu,hwinfo_*}.go`、`llm/internal/gpu`。
- **状态**：done（2026-11-27）。见进度日志。akio 的 A247（有效用户）、A248（向进程组发信号）和 A249（文件系统的空间）已替换其临时做法（akio `a8171fda`）。

### I109 角色的页面

- **做什么**：每个角色的 `console`，与 `admin.console` 一样在登录之后，以及 `admin.console` 上的角色模块：改名后的 fit 工作台
  页面（决定 037）、供页面使用的隧道 API 和 LLM 角色的 `/mesh/*`、`/node/*`、`/hub/*`、`/proxy/*` 方法，每个修改都作为一次
  配置编辑写回角色的成员。
- **完成标准**：移植后的 fit 角色页面测试通过；页面的修改被应用、进入历史，不能加载时被拒绝。
- **涉及**：`akit-admin`、`akit-tunnel`、`akit-llm`、`tools/console-pages.py`。
- **fit**：`app/roleconsole`、`app/workbench`、`tunnel/*/api.go`、`llm/internal/webui`。
- **状态**：角色的控制台与 hub 的页面 done（2026-11-27）；隧道 node 和 proxy 的页面拆为 I109b，LLM 角色的页面拆为 I109c
  （决定第 46 行）。见进度日志。

### I109b 隧道 node 和 proxy 的页面

- **做什么**：node 的模块（fit 的 `tunnel/node/api.go`：其状态，含与各 hub 的链路、各服务的往返时间和隧道；添加、修改、删除 hub；
  设置服务；关闭隧道）和 proxy 的模块（fit 的 `tunnel/proxy/api.go`：其状态，含每个 hub 的 node 及其按往返时间的份额（fit 的
  `Weights`）、转发和 web 代理；其 hub；向某 hub 的 node 询问信息或设置服务；其 meta；添加和删除转发；关闭隧道），在 I109
  的控制台上提供；`akit run` 不再拒绝它们的 `console`。
- **完成标准**：移植后的 fit node 和 proxy 页面测试通过；页面上的修改被应用、进入历史，不能加载时被拒绝。
- **涉及**：`akit-tunnel`。
- **fit**：`tunnel/node/api.go`、`tunnel/proxy/api.go`、`tunnel/internal/common/hubs.go`。
- **状态**：done（2026-11-27）。见进度日志。同时，角色控制台的证书在其文件变化时重新读取（决定第 45 和 61 行）。

### I109c LLM 角色的页面

- **做什么**：在 I109 的控制台上为 LLM 的 hub、node 和 proxy 提供 fit 的 `llm/internal/webui`：`GET /api/me`（用户、角色的身份、
  proxy 的 API URL），对角色路由器的每个方法提供 `POST /api/rpc<method>`，经 `akit_llm::local::Local`（I106b）以角色自己的
  页面身份在角色的池上调用，对其流方法提供 `POST /api/stream<method>`，以 Server-Sent Events 返回，同时至多 16 个，每帧只在
  浏览器取走后才还给流，每次等待至多 30 秒；编辑由方法自己的 `role::Base::edit` 写回；`akit run` 提供它们的 `console`。
- **完成标准**：移植后的 fit `webui` 测试（`api_test.go`）在 akit 的 hub、node 和 proxy 上通过。
- **涉及**：`akit-llm`。
- **fit**：`llm/internal/webui`、`llm/internal/role`（`applyConsole`）。
- **状态**：done（2026-11-27）。见进度日志。页面调用而角色尚缺的方法属于 I109d（决定第 47 行）。

### I109d LLM 角色供页面使用的方法

- **做什么**：fit 的 LLM 页面调用而 akit 的角色尚缺的方法：`/mesh/dial`、`/mesh/undial`、`/mesh/kick`、`/mesh/listen`、
  `/mesh/limits/get` 和 `/set`、`/mesh/tokens/list`、`/create`、`/expiry` 和 `/revoke`（fit 的 `llm/internal/role`），以及
  proxy 的 `/proxy/api/get` 和 `/set`、`/proxy/keys/list`、`/create` 和 `/delete`、`/proxy/models`、`/proxy/node/list`、
  `/proxy/profile/set` 和 `/proxy/stats`（fit 的 `llm/proxy`），每个修改都用 `role::Base::edit` 写回；身份的 `http_url`，
  即控制台的 URL。
- **完成标准**：移植后的 fit 角色和 proxy 方法测试通过；页面的调用与 fit 的应答一致。
- **涉及**：`akit-llm`。
- **fit**：`llm/internal/role/{role,settings,tokens}.go`、`llm/proxy/{keys,nodes,stats,role}.go`。
- **状态**：done（2026-11-27）。见进度日志。控制台的 URL 是其控制台服务器告诉角色的那个
  （`akit_roles::pages::Module::console_url`，决定第 64 行），控制台启动时才选定的端口也一样。

### WebRTC

fit 的 I87 和 I108–I111（其 [WebRTC 指南](https://github.com/lesismal/fit/blob/main/docs/webrtc.zh-CN.md)、其决定 029，
以及其包 `webrtc/turn`、`webrtc/media` 和 `config/webrtc.go`），分五次迭代（[决定 039](decisions/039-webrtc.zh-CN.md)）。
配置中的三个角色，由 I100 的宿主在监听器的 akio 引擎上运行：`webrtc.turn`，基于 `akio-turn` 的 TURN 服务器（RFC 8656）；
`webrtc.media`，`whip` 和 `whep` 处理器的 PeerConnection 共享的 UDP 端口，基于 `akio-webrtc` ICE lite `RtcServer` 的 SFU；
`webrtc.proxy`，`webrtc_proxy` 处理器后面的媒体服务器的 peer 经由其中继的 UDP 端口，每个新 peer 按其首个 STUN 请求的
ICE ufrag 路由。它们对外显示的是 akit 的名字（决定 037：`SOFTWARE` 为 `akit`，指标 `akit_turn_*` 和 `akit_webrtc_*`）；
线上协议是 RFC 的，因此 fit 和 akio 的客户端、浏览器和 pion 都能同样访问它们。处理器的 `auth` 引用一个 `media_auth`
策略，属于流媒体与媒体鉴权路线：在该路线读取 `media_auth` 之前，它作为尚不支持被拒绝。

### I110 WebRTC I：配置中的 `webrtc`

- **做什么**：`webrtc.turn`、`webrtc.media` 和 `webrtc.proxy` 与其余配置一样严格读取，字段、默认值、范围和检查与 fit 的
  相同（`config/webrtc.go`）：TURN 服务器的 `listen`、`listen_tcp`、带 `tls.certificates` 的 `listen_tls`、`realm`、`users`
  （密码或由其派生的密钥）、`secret`、同一地址族的 `relay_ip` 和 `public_ip`、端口范围、配额、上限、生存期、
  `allowed_peers` 和 `denied_peers`（前缀、地址，或地址加端口）；媒体服务器的 `listen`、`public_ips`、`ice_servers`
  （`stun:`、`stuns:`、`turn:`、`turns:`，可安全放入 `Link` 头）、`turn_urls`（需要 `webrtc.turn` 的 `secret`）、`codecs`
  和各项限制；代理的 `listen`、`public_ips`、各项限制、`relay_ip` 和端口范围；各自的 `access`。它们的地址加入"一个地址
  一个服务器"的检查（fit 的 `config/bindings.go`）。处理器 `whip`、`whep`（`stream`，由 1 到 128 个 `[A-Za-z0-9._~-]`
  组成的名字）和 `webrtc_proxy`（`upstream`、`media_addrs`、`timeout`、`max_sdp_bytes`、`action`），其 `auth` 作为尚不
  支持被拒绝。在角色和处理器由其迭代运行之前，`akit run` 拒绝它们。
- **完成标准**：移植后的 fit `config/webrtc_test.go` 以及 `bindings_test.go` 和 `more_test.go` 的 WebRTC 用例通过；
  fit-examples 的 `webrtc-turn`、`whip-whep` 和 `webrtc-proxy` 通过门禁；配置参考列出每个字段；v1 冻结把它们标为新增。
- **涉及**：`akit-config`（`webrtc`）、`akit`、`tests/compat`、`docs/reference`。
- **fit**：`config/webrtc.go`、`config/bindings.go`、`webrtc/media/handler.go`、`webrtc/media/proxyhttp.go`；I87、I109、I110。
- **状态**：已完成（2026-11-27）。见进度日志。处理器在其角色运行之前回答 503（同 fit），`akit run` 拒绝它们。

### I111 WebRTC II：TURN 服务器

- **做什么**：基于 `akio-turn` 的 `TurnServer` 的 `webrtc.turn`，由 `akit run` 运行：`listen` 上的 UDP（每个地址一个绑定，
  `access` 过滤新客户端的数据报）、`listen_tcp` 上的 TCP 和 `listen_tls` 上的 TLS（`TurnServer::stream`，akio-tls 使用来自
  文件的证书）；用户的密钥和 coturn 风格的 `secret`（限时凭据）、realm、`relay_ip` 和 `public_ip`；`max_allocations`（508）、
  `max_allocations_per_user`（486）、`max_permissions`、`max_channels` 和各生存期；在 akio-turn 对内部地址的拒绝之上的
  peer 规则，感知端口，akit 自己的地址只能在 `allowed_peers` 指明的端口上访问；重新加载时就地修改用户、secret、peer 规则
  和 access，其余变化启动新服务器，旧服务器在 `-shutdown-timeout` 内排空；`webrtc` 日志器；服务器的计数器进入 `/metrics`。
  akio-turn 缺少 fit 的钩子之处（中继端口范围、用户名的带宽、事件、就地修改的限制、排空、nonce 密钥、流的上限），提交
  akio 请求并记录临时方案。
- **完成标准**：在 akio-turn 能支持之处，移植后的 fit `webrtc/turn` 测试通过，使用 `akio-turn` 的客户端和 fib 的客户端
  （从 fit 的模块树构建的 Go 程序）：allocation 经 indication 和 channel 与 peer 双向中继，基于 UDP、TCP 和 TLS；错误的
  密码和过期的限时凭据被拒绝；配额以 486 和 508 拒绝；私有 peer 除非被允许否则被拒绝；重新加载用户保留 allocation，
  重新加载地址则迁移服务器。
- **涉及**：`akit-webrtc`（新，`turn`）、`akit`、`akit-roles`。
- **fit**：`webrtc/turn`；I87、I111。
- **状态**：已完成（2026-11-27）。见进度日志。在 akio 的 A256-A258 之前的临时方案（决定 039）：运行时拒绝端口范围；带宽、
  nonce secret 和流的上限不生效。

### I112 WebRTC III：基于 akio 钩子的 TURN 服务器

- **做什么**：akio 满足其请求后替换 I111 的临时方案：从 `port_min` 到 `port_max` 的中继、`user_bandwidth`（每个用户名
  和方向一个令牌桶，超出的数据报被丢弃并计数）、计数并记录的事件（分配、刷新、按原因释放、按错误码拒绝、凭据失败）、
  就地修改的配额、上限和生存期、拒绝新 allocation 而让已有 allocation 自然结束的排空、`nonce_secret`、
  `max_stream_message` 和 `stream_idle_timeout`、服务器的客户端可访问服务器自己的中继地址。
- **等待**：akio API 请求 A256、A257 和 A258。
- **完成标准**：移植后的 fit I111 的 `webrtc/turn` 测试通过（`turn_test.go` 的带宽、事件、上限和排空用例，`apply_test.go`）。
- **涉及**：`akit-webrtc`。
- **fit**：`webrtc/turn`、`webrtc/turn/limiter.go`；I111。
- **状态**：已完成（2026-11-27）。见进度日志。

### I113 WebRTC IV：WHIP 和 WHEP

- **做什么**：基于 `akio-webrtc` `RtcServer` 的 `webrtc.media`（ICE lite，所有 PeerConnection 共用一个 UDP 端口，`access`
  过滤新地址的数据报），以及处理器 `whip` 和 `whep`：用发布者各类媒体中第一个列于 `codecs` 的编解码器应答其 offer，
  其媒体转发给其流的每个观看者，观看者的关键帧请求最多每 `key_frame_interval` 转给它一次；`max_bitrate` 以 REMB 告知，
  并以两秒的突发量强制执行；按 RFC 9725 和 WHEP 草案处理 DELETE 和 OPTIONS（PATCH 回答 405，同 fit）；`Link` 头中的
  ICE 服务器和带有由 `webrtc.turn` 的 secret 生成凭据的 `turn_urls`；各项限制（PeerConnection、流、每个流的观看者、
  offer 的大小）、`connect_timeout` 和 `ice_timeout`；保持 `listen` 和 `public_ips` 不变的重新加载保留会话，否则结束会话；
  `/metrics`。
- **等待**：没有阻塞它的：akio 请求 A259（每个 peer 自己的配置）、A260（RTP 转发）和 A261（发送 REMB、ICE 超时）都有
  计划的临时方案，其中包括以转发帧代替转发包。
- **完成标准**：移植后的 fit `webrtc/media` 媒体服务器测试通过，以 akio-webrtc 的 `Endpoint` 作为发布者和观看者，fib 的
  PeerConnection（Go 程序）经 akit 发布和播放：发布者离开时其观看者结束；慢的和断开的观看者不拖住发布者；限制生效。
- **涉及**：`akit-webrtc`（`media`）、`akit-handler` 或 `akit`、`akit-roles`。
- **fit**：`webrtc/media/{media,session,handler}.go`；I109。
- **状态**：已完成（2026-11-27）。见进度日志。

### I114 WebRTC V：代理的 WHIP 和 WHEP

- **做什么**：处理器 `webrtc_proxy` 和角色 `webrtc.proxy`：offer 发给路由 upstream 中的一个媒体服务器（其选择、健康检查和
  超时），应答中的 candidate 换成代理的端口，其 ufrag 与媒体服务器的地址对应记下（`media_addrs`，或应答中的第一个 host
  或 server-reflexive candidate），会话的 URL 改写为 akit 的；UDP 端口按新 peer 地址首个 STUN Binding 请求的 USERNAME
  路由，此后经其自己的一个朝向媒体服务器的套接字（`relay_ip`、端口范围）中继其五元组，带 `max_sessions`、`max_relays`
  （每个会话 8 个）、`session_timeout` 和 `idle_timeout`。
- **完成标准**：移植后的 fit `proxy_test.go`、`proxy_edges_test.go` 和 `proxy_ports_test.go` 通过：一个 akit 端口后的两个
  媒体服务器各自得到自己的 peer；peer 在其 Binding 请求之前的数据报被丢弃；离开的媒体服务器释放其路由。
- **涉及**：`akit-webrtc`（`proxy`）、`akit-upstream`、`akit`。
- **fit**：`webrtc/media/{proxy,proxyhttp,relay}.go`；I110、I111。
- **状态**：已完成（2026-11-27）。见进度日志。

### 流媒体与媒体认证

fit 的 I115–I117（其[流媒体指南](https://github.com/lesismal/fit/blob/main/docs/streaming.zh-CN.md)、其决定 030，以及其包
`mediaauth`、`streaming` 和 `handler/mediapages`、`config/mediaauth.go` 和 `config/streaming.go`），分七次迭代
（[决定 040](decisions/040-streaming-and-media-auth.zh-CN.md)）。`media_auth` 命名规定谁可以推送和播放哪些流的策略；`streaming`
在监听器的引擎上、与网关并列运行一个基于 akio-media 的媒体中心，带有自己的 RTMP、RTSP 和 SRT 监听器，以及通过 HTTP-FLV、HLS
和 WHEP 播放其流的处理器；fit 的媒体页面是基于 WHIP 和 WHEP 的房间通话以及推流和播放页面。akit 对外显示的名字都是 akit 的
（决定 037：cookie `akit_media_token`、`akit media-token`、指标 `akit_streaming_*`）；akit 签发的 token 采用 fit 的格式，使双方
互认对方的 token（决定 040）。媒体协议都是标准协议，因此 akit 的角色与 fit 的角色可通过 ffmpeg 和标准客户端互通。fit 之后在
这些成员上新增的内容（I119 的密钥环和 `media_tokens`、媒体库的频道、推送目标和签名 URL）属于“媒体库与频道”路线，在此之前作为
“尚不支持”拒绝。

### I120 流媒体与媒体认证 I：配置中的 `media_auth` 和 `streaming`

- **做什么**：两个成员与其余配置一样严格读取，字段、默认值、范围和检查与 fit 的相同（`config/mediaauth.go`、
  `config/streaming.go`）：策略的名字、token（或其 SHA-256）、用户（密码或 bcrypt 哈希）、`secret` 或 `secret_file`、`public`、
  `token_ttl` 和流模式；角色的上限、其 `rtmp`、`rtsp`、`srt` 和 `webrtc` 监听器及其超时和上限，以及其 `access`；监听器跨文件
  引用的策略；其地址参与“一个地址一个服务器”的检查。作为“尚不支持”拒绝：策略的 `keys` 和 `url_signing`（fit 的 I119、媒体库）、
  角色的 `channels` 和 `push`（媒体库）、`mptcp`、RTMP 的 `max_message_bytes`（akio A263）、RTSP 的 `auth_methods`、`realm` 和
  `idle_timeout`（akio A264）。在 I121 和 I122 运行它们之前，`akit run` 拒绝带有这两个成员之一的配置。
- **完成标准**：移植后的 fit `config/mediaauth_test.go` 和 `streaming_test.go` 用例通过（akit 作为“尚不支持”拒绝的用例按拒绝
  处理）；fit-examples 的 `streaming` 除其处理器外通过门禁；配置参考列出每个字段；v1 冻结把它们标为新增。
- **涉及**：`akit-config`（`media`、`binds`）、`akit-roles`（`members`）、`akit`、`tests/compat`、`docs/reference`。
- **fit**：`config/mediaauth.go`、`config/streaming.go`、`config/bindings.go`；I115、I116。
- **状态**：已完成（2026-11-27）。见进度日志。

### I121 媒体认证 II：策略、检查、`akit media-token`

- **做什么**：把 fit 的 `mediaauth` 包做成新 crate `akit-media`：静态 token 和签名 token（fit 的格式）、带明文密码（常数时间比较）
  或 bcrypt 哈希的用户（在 crate 自己的有界池上检查，与 fit 相同：CPU 数的四分之一、最多 256 个等待、5 秒；验证正确的密码以策略
  随机密钥下的 HMAC 记住）、公开的动作、流模式；HTTP 请求的凭据（`Bearer`、`Basic`、`?token=`、cookie `akit_media_token`）和
  URL 查询中的凭据；HTTP 请求的守卫（401 带 Bearer 质询、403、503 带 `Retry-After`；bcrypt 检查期间挂起请求）；查询参数中的
  token 在访问日志中写为 `REDACTED`；按引擎和名字查找的策略，由 `media_auth` 角色在每次应用配置时就地修改；`secret_file` 在每次
  应用时读取并由 `-watch-certs` 监视；`akit media-token`。
- **完成标准**：移植后的 fit `mediaauth_test.go` 用例（匹配、允许、公开、bcrypt、签发、注册表、密钥文件）和 `TestGuard` 通过；
  接受 fit 的 `media-token` 签发的 token，且对相同声明 akit 签发的 token 与 fit 的逐字节相同；`akit media-token` 签发策略接受的
  token，并像 fit 一样拒绝错误用法。
- **涉及**：`akit-media`（新增：`auth`、`http`、`role`）、`akit`（`media-token`、`ROLES`）。
- **fit**：`mediaauth/mediaauth.go`、`http.go`、`registry.go`、`pool.go`、`cli/mediatoken.go`；I115。
- **状态**：已完成（2026-11-27）。见进度日志。

### I122 流媒体 I：角色的媒体中心及其 RTMP、RTSP 和 SRT 监听器

- **做什么**：`akit run` 基于 akio-media 的 hub 运行 `streaming`，其监听器加到监听器的引擎上：RTMP、RTSP（交织 RTP；请求 UDP 的
  SETUP 答复 461）和 SRT，各自带 `auth`（RTMP 的查询参数、SRT 的 stream ID、在 akio A264 之前 RTSP 的 URL 查询参数）、
  `max_conns`、超时和 `play_wait`，以及基于 akio 接入过滤器的角色 `access` 和全局 `access`；重载时就地修改 `auth` 和
  `access`，其他字段变化的监听器重启，上限变化时重启 hub；bcrypt 用户在池检查密码期间以各协议的重试方式拒绝一次；指标
  `akit_streaming_*`。
- **完成标准**：移植后的 fit `streaming_test.go`、`listeners_test.go`、`limits_test.go` 和 `access_test.go` 用例通过，按 hub 的
  状态而非时间同步；ffmpeg 通过 RTMP、RTSP 和 SRT（若其构建带 libsrt）用有效和无效凭据推流并分别回放，同样的命令对 fit 的二进制
  也通过；上限和重载都成立。
- **涉及**：`akit-media`（`streaming`）、`akit`（`ROLES`）、`docs/reference`。
- **fit**：`streaming/streaming.go`、`listeners.go`、`rtspauth.go`；I116。
- **状态**：已完成（2026-11-27），RTSP 的凭据和 SRT 资源的查询参数采用临时做法（akio A264、A265）。见进度日志。

### I123 流媒体 II：`httpflv` 和 `hls`

- **做什么**：基于 akio-media 的 `HttpFlv` 和 `Hls` 的处理器，带 `prefix`、`auth`（I121 的守卫）、`wait` 和 `play_wait`、`cors`；
  HLS 的 `format`（另一种格式用 `?format=`）、`target_duration`、`part_duration`（LL-HLS）、`playlist_size`、`max_bytes` 和
  `idle_timeout`，参数不变的重载保留其分片，带 `?token=` 获取的播放列表把 token 交给其中的每个 URI；角色未运行时答复 503。
- **完成标准**：移植后的 fit 处理器测试通过；HTTP-FLV、WebSocket-FLV 和 HLS（fMP4 和 MPEG-TS）带凭据可以播放、不带则被拒绝；
  门禁除 `stream_whip` 和 `stream_whep` 外接受 fit-examples 的 `streaming`。
- **涉及**：`akit-media`（`handlers`）、`akit-config`、`akit`、`tests/compat`、`docs/reference`。
- **fit**：`streaming/handlers.go`；I116。
- **状态**：已完成（2026-11-27），前缀和第二种格式采用临时做法（akio A266）。见进度日志。

### I124 流媒体 III：`streaming.webrtc`、`stream_whip` 和 `stream_whep`

- **做什么**：基于 akio-media 的 `webrtc` 特性（akio-webrtc，单个 UDP 端口上的 ICE lite 代理）的角色 WebRTC 端口，以及向 hub
  推送和从 hub 播放的 `stream_whip` 和 `stream_whep`：POST 上的 `auth`、会话的 PATCH 和 DELETE 不需要凭据、`max_sessions`、
  `connect_timeout`、`play_wait`、`max_offer_bytes`、`public_ips`，以及放在 `Link` 头字段中的 `ice_servers`。
- **完成标准**：移植后的 fit WHIP 和 WHEP 测试通过；通过 WHIP 推送的流可通过 RTMP 和 HLS 播放，通过 RTMP 推送的流可通过 WHEP
  播放；fit-examples 的 `streaming` 有效。
- **涉及**：`akit-media`、`akit-config`、`tests/compat`、`docs/reference`。
- **fit**：`streaming/handlers.go`、`listeners.go`（`applyWebRTC`）；I116。
- **状态**：已完成（2026-11-27），`play_wait` 和端口 0 采用临时做法（akio A267、A268）。见进度日志。

### I125 媒体页面

- **做什么**：fit 的 I117：处理器 `media_pages`，其资源为改名后的 fit 资源（决定 037），基于策略用户的登录，以 HttpOnly cookie
  `akit_media_token` 签发签名 token，以及有界的房间 API；移植 I118 时一并加入其聊天。
- **完成标准**：移植后的 fit `handler/mediapages` 测试通过；fit-examples 的 `media-pages` 有效。
- **涉及**：`akit-media`（`pages`）、`akit-config`、`tests/compat`、`docs/reference`。
- **fit**：`handler/mediapages`；I117、I118。
- **状态**：已完成（2026-11-27），含聊天（fit 的 I118）；`libraries`、`vod` 和 `channels` 等待媒体库那条线。见进度日志。

### I126 WebRTC 路线的处理器上的媒体认证

- **做什么**：按 fit 的 I115，在 `whip`、`whep` 和 `webrtc_proxy`（带 `action`）上用 I121 的守卫实现 `auth`，会话的 DELETE 不需要
  凭据。
- **完成标准**：移植后的 fit 中这些处理器上 `auth` 的测试通过。
- **涉及**：WebRTC 路线的处理器、`akit-config`。
- **fit**：`webrtc/media`；I115。
- **状态**：已完成（`whip` 和 `whep` 于 2026-11-27，`webrtc_proxy` 于 I114 落地后的 2026-11-28）。见进度日志。

### 媒体库与频道

fit 的 I131–I139（其[媒体库指南](https://github.com/lesismal/fit/blob/main/docs/media-library.zh-CN.md)、其决定 032，以及其包
`medialib`、`handler/vod`、`streaming/channels`、`mediaauth` 的 `urlsign.go` 和 `sessions.go`、`handler/mediatokens` 和
`handler/mediapages` 的媒体库与播放器页面），加上签名 URL 所依赖的 fit 的 I119（`media_auth` 的 `keys` 和 `media_tokens`），分十次
迭代（[决定 043](decisions/043-media-library.zh-CN.md)）。媒体库是扫描成目录的若干 MP4 文件目录；`vod` 把条目以 HLS 提供：不转码，
按样本表在关键帧处切出 fMP4 或 MPEG-TS 分片，并支持按范围下载文件本身；频道把条目作为直播流播放进流媒体角色的媒体中心，推送
目标再把它转发给外部服务器；`url_signing` 生成会过期的播放 URL，绑定到一个资源，并可按需绑定观看者的地址和会话；`encrypt` 提供
AES-128 分片，只有该资源的授权才能取到其密钥。fit 为本路线向 fib 请求的，akio-media 都已具备：非分片 MP4 文件的读取器和把它切成
分片的规划器（`akio_media::mp4`，akio ADR-097：fit 的 I131、fib 的 A64）、fMP4 和 MPEG-TS 复用器，以及其直播 HLS 中的 AES-128 和
SAMPLE-AES（fib 的 A69）；它缺少的部分作为 akio A295–A300 请求。akit 对外显示的名字是 akit 的（决定 037），格式是 fit 的（决定 043）。

### I140 媒体库 I：决定 043，配置中的 `media_library`

- **做什么**：决定 043；按 fit 的 `config/medialibrary.go` 读取顶层的 `media_library`：命名的媒体库，带 `roots`、`files` 和 `exclude`
  模式、`follow_symlinks`、`scan_interval`、目录和文件池的上限、`secret` 或 `secret_file`，以及上传的 `upload_dir`、
  `max_upload_bytes`、`max_uploads`、`min_free_bytes` 和 `upload_expiry`，默认值和检查与 fit 相同（名字唯一、根目录互不包含、
  模式、`upload_dir` 位于某个根目录内）；在 I141 运行它之前 `akit run` 拒绝该成员。fit 的 I131（MP4 读取器）对 akit 没有要求：
  akio-media 的 `mp4` 就是它。
- **完成标准**：移植后的 fit 的 `config/medialibrary_test.go` 用例通过；参考文档列出每个字段；v1 冻结把它们标为新增。
- **涉及**：`akit-config`（`medialib`）、`akit-roles`（`members`）、`tests/compat`、`docs/reference`。
- **fit**：`config/medialibrary.go`；I131、I132。
- **状态**：已完成（2026-11-27）；上传的字段在 I149 之前作为“尚不支持”拒绝。见进度日志。

### I141 媒体库 II：目录

- **做什么**：在 `akit-media` 中实现 fit 的 `medialib`：角色 `media_library` 按名字保存每个引擎的媒体库，重载时原地修改；媒体库在
  自己的线程上扫描：创建时、每个 `scan_interval`、重载改变了扫描内容时以及被请求时；遍历根目录，受 `max_files` 和 fit 的深度
  限制，除非 `follow_symlinks`，否则拒绝指向根目录之外的符号链接；按边车文件（`<name>.json`）或按名字（版本标签、字幕、海报）把
  文件归组为条目，ID 来自路径或边车文件；用 akio-media 的 `mp4` 探测媒体文件（同时至多 `max_probes` 个），未变化的文件不再探测，
  列出问题，目录受 `max_items` 和 `max_catalog_bytes` 限制；服务时读取文件所用的文件池；解析后的影片（其样本表）在
  `max_table_bytes` 内保留，对所有等待的请求只读取一次；字幕转为 WebVTT；Admin API 的 `GET /media/library`、
  `GET /media/library/<name>`、`GET /media/library/<name>/items/<id>` 和 `POST /media/library/<name>/rescan`；指标
  `akit_media_library_*`。
- **完成标准**：移植后的 fit 的 `medialib` 中关于目录、扫描、样本表和文件池的测试在 fit 的测试素材上通过（条目、ID、版本和问题与
  fit 列出的相同），以媒体库的状态而非时间同步；fit 的程序和 akit 对同一媒体库列出相同的内容。
- **涉及**：`akit-media`（`library`）、`akit`（`ROLES`）、`akit-admin`。
- **fit**：`medialib`、`admin/medialib.go`；I132。
- **状态**：已完成（2026-11-27），在 akio 的 A295 之前探测会整个读取 `moov`。见进度日志。

### I142 点播：`vod`

- **做什么**：在媒体库上实现 fit 的 `handler/vod`：每个条目一个多码率播放列表（各版本作为变体，带 `BANDWIDTH`、`RESOLUTION` 和
  `CODECS`；音频组和字幕组）、由 akio-media 的 `mp4::Plan` 在 `segment_duration` 附近切出的 fMP4 或 MPEG-TS 分片的媒体播放列表、
  初始化段、WebVTT、海报，以及带 `Range` 的文件本身；fit 的 URL 命名；在媒体库的文件池上由解析后的影片构建，保存在受 `max_bytes`
  和 `max_segment_bytes` 限制、由相同参数的处理器共享的缓存中；`ETag`、`Last-Modified` 和 `cache_control`；`auth` 对
  `vod/<library>/<id>` 检查动作 `play`；媒体库首次扫描之前回答 503。
- **完成标准**：移植后的 fit 的 `handler/vod` 测试通过；ffprobe 能读取 fit 测试素材的每个播放列表和分片；ffmpeg 能通过 akit 的播放
  列表播放条目；播放中被改变的文件回答 404，其缓存项被丢弃；fit 的程序和 akit 对同一媒体库提供相同的变体。
- **涉及**：`akit-media`（`vod`）、`akit-config`、`tests/compat`、`docs/reference`。
- **fit**：`handler/vod`；I133。
- **状态**：已完成（2026-11-28），`encrypt` 在 I147 之前作为“尚不支持”拒绝，`timeout` 采用临时做法（akio A296）。见进度日志。

### I143 媒体 token：`media_auth` 的 `keys` 和 `media_tokens`

- **做什么**：fit 的 I119：策略的 `keys` 密钥环取代 `secret` 或 `secret_file`（token 用一个密钥签名，对所有密钥校验），以及处理器
  `media_tokens`，网站后端调用它批量签发 token 和撤销密钥（在有界池上原子地向其文件写入 32 个随机字节）。
- **完成标准**：移植后的 fit 的 `handler/mediatokens` 测试和 `mediaauth` 的密钥环测试通过；fit 用命名密钥签发的 token 被 akit 接受，
  反之亦然。
- **涉及**：`akit-config`（`media`）、`akit-media`（`auth`、`tokens`）。
- **fit**：`handler/mediatokens`、`mediaauth/manage.go`；I119。
- **状态**：已完成（2026-11-28）；`url_base` 和 `url_prefixes` 随 I144 而来。见进度日志。

### I144 会过期的播放 URL：`url_signing`

- **做什么**：fit 的 I135：`media_auth` 的 `url_signing`（`ttl`、`play_grace`、观看者的地址或其 /24 或 /64、会话、`cookie`、带
  `on_limit` 的 `max_sessions`、`referers`、`origins`）；对资源的路径前缀签名的 URL，由 `vod`、`hls` 和 `httpflv` 在 I/O 线程上
  不经回调地检查；播放列表把子授权交给其分片、密钥和字幕；按主体跟踪并限制会话；`media_tokens` 的 `POST <prefix>/urls`；token
  和签名写为 `REDACTED`。
- **完成标准**：移植后的 fit 的 `mediaauth/urlsign_test.go` 和 `handler/mediatokens/urls_test.go` 用例通过；对相同的密钥和资源，fit
  签发的 URL 能在 akit 上播放，akit 签发的能在 fit 上播放。
- **涉及**：`akit-config`、`akit-media`。
- **fit**：`mediaauth/urlsign.go`、`sessions.go`、`viewer.go`、`handler/mediatokens/urls.go`；I135。
- **状态**：已完成（2026-11-28）；Admin API 的会话和拒绝计数随控制台页面而来（I149）。见进度日志。

### I145 频道：作为直播流播放的文件

- **做什么**：fit 的 I134 的频道：`streaming.channels`，媒体库条目按顺序、随机、循环或按某时区的时间表播放，以频道的流名发布进媒体
  中心，按样本时间在 akio 的定时器上定速，条目之间时间戳连续，由每种出口提供；重载在下一个条目生效；Admin API 列出频道，并能
  启动、停止和跳过。
- **完成标准**：移植后的 fit 的 `streaming/channels` 测试通过，以媒体中心的状态而非时间同步；ffmpeg 通过 HLS 和 RTMP 连续播放两个
  条目，没有间隙或跳变。
- **涉及**：`akit-config`（`media`）、`akit-media`（`channels`）、`akit-admin`。
- **fit**：`streaming/channels`；I134。
- **状态**：已完成（2026-11-28）；在 akio 的 A296 之前，计时器在 akit-media 的计时线程上。见进度日志。

### I146 推送目标

- **做什么**：fit 的 I134 的 `push`：`streaming.push` 和频道的 `push`，把媒体中心的流转发给外部 RTMP 或 SRT 服务器，带退避重连，
  在保持其流、URL 和 `connect_timeout` 不变的重载中保留连接；其状态在 Admin API 中。
- **完成标准**：移植后的 fit 的推送测试通过；目标（akit 自身和 fit 的角色）收到流，并在其重启后重新收到。
- **涉及**：`akit-config`、`akit-media`（`channels`）。
- **fit**：`streaming/channels/push.go`；I134。
- **状态**：已完成（2026-11-28）；`rtmps://` 等待 akio 的 A297，RTMP 推流的回调等待 A298。见进度日志。

### I147 加密分片

- **做什么**：fit 的 I136：`vod` 上的 `encrypt`（每个分片 AES-128，每个条目一个由媒体库密钥派生的密钥，IV 为分片序号）和频道 HLS
  上的 `encrypt`（akio-media 的 `HlsEncryption`，每个频道一个密钥，每 `key_rotation` 个分片轮换）；密钥只提供给持有该资源授权
  的请求。
- **完成标准**：移植后的 fit 的加密测试通过；ffmpeg 能播放加密的条目和频道；没有授权、或持有其他资源授权的密钥请求被拒绝；对相同
  的密钥、媒体库和条目，fit 派生的密钥与 akit 的相同。
- **涉及**：`akit-media`（`library`、`vod`、`channels`）、`akit-config`。
- **fit**：`medialib/keys.go`、`handler/vod`、`streaming`；I136。
- **状态**：已完成（2026-11-28）。见进度日志。

### I148 视频网站：媒体页面的媒体库页面和播放器页面

- **做什么**：fit 的 I137：`media_pages` 的 `libraries`、`vod` 和 `channels`，其在策略登录之后的媒体库页面和播放器页面，通过
  `url_signing` 签名，按 fit 的方式内置 hls.js；fit-examples 的 `video-site` 纳入兼容性关卡；`docs/media-library.md` 及其中文版。
- **完成标准**：移植后的 fit 的 `handler/mediapages` 媒体库和播放器测试通过；fit-examples 的 `video-site` 通过关卡。
- **涉及**：`akit-media`（`pages`）、`akit-config`、`tests/compat`、`docs`。
- **fit**：`handler/mediapages`；I137。
- **状态**：已完成（2026-11-28）；指南是 `docs/guides/media-library.zh-CN.md`，与 akit 的其他指南放在一起。见进度日志。

### I149 控制台的媒体库页面，及其文件管理

- **做什么**：fit 的 I138 和 I139：控制台中媒体库、带预览的条目、频道、URL 签名和会话的页面；从这些页面管理媒体库的文件：可续传的
  上传到 `upload_dir`（`POST`、`PATCH`、`HEAD`）、重命名、移动和删除、边车文件编辑，使用中的除非强制均被拒绝；其背后的 Admin
  API 端点。
- **完成标准**：移植后的 fit 的 `medialib` 上传和管理测试通过；页面在浏览器中对运行中的 akit 正常工作。
- **涉及**：`akit-media`（`library`）、`akit-admin`。
- **fit**：`medialib/upload.go`、`medialib/manage.go`、工作台的 `gw.medialib`；I138、I139。
- **状态**：已完成（2026-11-28）：页面的只读部分及其端点、上传，以及文件的重命名、移动、删除和补充说明文件的编辑。见进度日志。

### BitTorrent

fit 的 I196–I210（其 [BitTorrent 指南](https://github.com/lesismal/fit/blob/main/docs/bittorrent.md)、
其决定 037、其包 `bittorrent`、`bittorrent/tracker`、`handler/btstream`、`handler/btpublish`、
`config/bittorrent*.go`），分为十个迭代。配置中的两个角色：`bittorrent.client` 下载并做种，种子保存在
其 `data_dir` 中跨重启保留；`bittorrent.tracker` 应答 announce 和 scrape，HTTP 经由路由的
`bt_tracker` 处理器，UDP 在其自己的 `listen` 上。它们运行在 akio-bittorrent 的 `Client` 和
`TrackerServer` 上，与网关并列，由 `akit run`（I100 的宿主）运行。fit 为它们向 fib 提出的需求
（fib 的 A75–A79、A85–A88），akio-bittorrent 缺少的部分 akit 向 akio 提出（A283–A288）：客户端运行在
监听器的引擎上、按地址拒绝 peer 并在运行时修改限制、tracker 存储的上限原地修改。角色的文件与 fit
相同（`torrents.json`、`torrents/<id>.torrent`），使数据目录可在 fit 与 akit 之间迁移；resume 数据
是 akio 自己的格式，fit 的会被拒绝并重新校验数据（决定第 75 行）。没有任何东西阻塞 I/O 线程：存储
和哈希在 akio-bittorrent 的磁盘池上运行，状态文件在角色自己的线程上写，tracker 的 announce 只是一次
查找加一个分片锁。fit 的 I205（互通、故障测试）放在每个角色自己的迭代中：akit 的 tracker 对 fit 的
客户端和 aria2c，akit 的客户端对 fit 的 tracker 和做种者，只在回环地址上。fit 的 I206（集群查看
成员的种子）等待集群管理路线。

### I150 BitTorrent I：配置中的 `bittorrent`

- **做什么**：`bittorrent.client` 和 `bittorrent.tracker` 与其余部分一样严格读取，字段、默认值、
  上限和检查与 fit 相同（`config/bittorrent.go`、`config/bittorrent_tracker.go`）：客户端的
  `listen` 和 `data_dir`（必填）、`download_dir`、`encryption`、`dht`、`pex`、`utp`、`lsd`、
  `disk_workers`、`disk_queue_bytes`、`save_interval`、`limits` 和 `console`；tracker 的 `listen`、
  `interval`、`min_interval`、`peer_ttl`、其存储的上限、`max_numwant`、`max_scrape`、`allow`、
  `allow_files`、`access` 和 `console`。客户端的端口以 TCP 和 UDP 进入"一个地址一个服务器"的检查，
  tracker 的以 UDP 进入（fit 的 `bindings.go`）；`bittorrent` 日志器。后续迭代才运行的内容以"尚不
  支持"拒绝并指明字段：`categories`、`watch_dir` 及其上限、`url_timeout`、`alt_speed`、客户端的
  `access`、akio 尚不能设置的限制（`max_conns`、`max_half_open`、`max_active_*`、`min_free_bytes`）、
  `publish`、`rss`、tracker 的 `auth`（media_auth）和 `store`。在角色的迭代运行它之前，`akit run`
  拒绝含有该角色的配置。
- **完成标准**：移植后的 fit `config/bittorrent_test.go` 和 `bittorrent_tracker_test.go` 用例通过；
  fit-examples 的 `bittorrent-*` 通过兼容性闸门，或只以"尚不支持"失败；参考手册列出每个字段；v1
  冻结把它们标为新增。
- **涉及**：`akit-config`（`bittorrent`）、`akit`、`tests/compat`、`docs/reference`。
- **fit**：`config/bittorrent.go`、`config/bittorrent_tracker.go`、`config/bindings.go`；I197、I201。
- **状态**：done（2026-11-27）。见进度日志。

### I151 BitTorrent II：tracker 角色

- **做什么**：基于 akio-bittorrent 的 `TrackerServer` 的 `bittorrent.tracker`，在新 crate
  `akit-bittorrent` 中：HTTP 的 announce 和 scrape 经由 `bt_tracker` 处理器（fit 的
  `bittorrent/tracker/handler.go`：按路径最后一段区分、拒绝以 failure reason 应答、角色未运行时
  503），UDP 在 `listen` 上加入监听器的引擎，角色的访问控制在 akio 的过滤器处执行，BEP 15 的连接 ID
  以跨重载保留的密钥生成；fit 的应答（`unregistered torrent`、`min interval`、默认 50 个 peer、至多
  `max_numwant`、UDP 应答不超过 1,400 字节、`max_scrape`）；允许列表可内联也可在文件中，文件变化时
  重新读取；HTTP 的访问控制在处理器中检查；统计（announce、scrape、按原因计的拒绝）；控制台的只读
  路由（`/api/stats`、`/api/torrents`、`/api/torrents/<hash>`）。只有允许列表、访问控制或应答变化的
  重载保留 swarm；存储上限的变化在 akio 的 A285 之前会建立新存储。
- **完成标准**：移植后的 fit tracker 测试通过（HTTP 和 UDP 的 announce 与 scrape、允许列表及其文件、
  访问控制、上限、重载、逐字节发送的客户端、垃圾数据报）；fit 的客户端和 aria2c（若已安装）向
  akit 的 tracker announce，两个 fit 客户端经由它互相找到。
- **涉及**：`akit-bittorrent`（新）、`akit-config`、`akit`。
- **fit**：`bittorrent/tracker`；I201、I209。
- **状态**：done（2026-11-27）。见进度日志。决定第 77 和 79 行的临时做法已基于 akio 的 A285 移除（2026-11-29）；其自己的 HTTP 和 UDP 实现保留（第 78 和 110 行）。

### I152 BitTorrent III：客户端角色

- **做什么**：基于 akio-bittorrent 的 `Client` 的 `bittorrent.client`（自 akio 的 A283 起运行在
  监听器的引擎上）：状态以 fit 的格式保存在 `data_dir` 中（`torrents.json`、`torrents/<id>.torrent`，
  resume 数据在 `resume/` 中），先写临时文件、同步再改名，由角色自己的线程至多每 `save_interval`
  写一次，种子列表变化时立即写，停止时也写；启动时恢复而不重新校验；重载原地修改速率和做种限制，
  当 `listen`、`encryption`、`dht`、`pex`、`utp`、`lsd`、`disk_workers` 或 `disk_queue_bytes`
  变化时建立新客户端（种子转移过去，不经校验继续），新的 `data_dir` 从该目录的状态开始；端口被占用时
  恢复旧客户端。角色的 API（以磁力链接或 .torrent 文件添加、删除时保留或删除数据、暂停、继续、列出、
  状态）和控制台的只读路由（`/api/torrents`、`/api/torrents/<id>`）。
- **完成标准**：移植后的 fit 角色测试通过（两个角色在回环地址上下载、重启后不读数据即继续、磁力链接的
  .torrent 被保存并从中恢复、重载限制时保留 peer、`listen` 变化时保留种子、损坏和过大的状态文件、
  损坏的种子仍被列出、API 的拒绝）；akit 的客户端从经由 fit 的 tracker 找到的 fit 做种客户端下载，
  fit 的客户端也从 akit 的下载。
- **涉及**：`akit-bittorrent`、`akit`。
- **fit**：`bittorrent/{role,state,api}.go`；I197。
- **状态**：done（2026-11-27）。见进度日志。akio 的 A283、A284 和 A286 的临时做法（决定第 75 行）自 akio `575ab8fe` 起已移除（2026-11-29）。

### I153 BitTorrent IV：添加种子、分类、队列

- **做什么**：同 fit 的 I198：基于 akio HTTP 客户端的 .torrent URL（32 MiB、5 次重定向、`url_timeout`、
  同时 4 个）、`watch_dir`（.torrent 和 .magnet 文件，`.done` 和 `.failed`）、分类（目录、限制、在该
  路线落地后对 `media_library` 重新扫描）、队列（`max_active_downloads`、`max_active_seeds`）、磁盘
  检查（`min_free_bytes`，akio 的 A249）。种子自己的下载目录需要 akio-bittorrent 为磁力链接提供的存储
  （A286）。
- **涉及**：`akit-bittorrent`、`akit-config`。
- **fit**：`bittorrent/{manage,fetch,watch}.go`；I198。
- **状态**：done（2026-11-27）。见进度日志。分类的 `limits` 属于 I154，其 `media_library` 属于媒体库路线；自 2026-11-29 起磁力链接基于 akio 的 A286 下载到其目录。

### I154 BitTorrent V：时间表、单个种子的限制、客户端的访问控制

- **做什么**：同 fit 的 I199：带每周时间表和时区的 `alt_speed`、分类和单个种子的限制、客户端的
  `access`（akio 的 A284：按地址拒绝 peer，重载拒绝它们时关闭连接），以及 akio 在运行时设置的连接
  限制（`max_conns`、`max_half_open`、`upload_slots`，A284）。
- **涉及**：`akit-bittorrent`、`akit-config`。
- **fit**：`bittorrent/manage.go`；I199。
- **状态**：done（2026-11-27）。见进度日志。客户端的 `access` 和连接限制，以及分类的 `max_conns` 和 `upload_slots`，基于 akio 的 A284 随 I154b 完成：done（2026-11-29）。

### I155 BitTorrent VI：`bt_stream`

- **做什么**：同 fit 的 I200：种子下载期间按范围提供其文件，被请求的范围先读（akio-bittorrent 的一个
  等待分片的读取器，A287）、`max_streams`、超时、从磁力链接添加的临时种子（`auth` 在 media_auth
  路线之后）。
- **涉及**：`akit-bittorrent`。
- **fit**：`handler/btstream`；I200。
- **状态**：done（2026-11-29）。见进度日志。流在重载后继续直到结束，而 fit 的 drain 会结束它们。

### I156 BitTorrent VII：发布

- **做什么**：同 fit 的 I202 和 I209：`bittorrent.client.publish` 和 `bt_publish` 处理器，目录在有界
  池上构建为混合种子，原地做种，web seed 指向 akit 的静态文件，跟随磁盘变化。
- **涉及**：`akit-bittorrent`、`akit-config`。
- **fit**：`bittorrent/{publish,publish_walk}.go`、`handler/btpublish`；I202、I209。
- **状态**：done（2026-11-28）。见进度日志。自 akio 的 A288 起（2026-11-29），`whole_dir` 构建遍历保留的文件，构建随其条目停止。

### I157 BitTorrent VIII：Admin API、事件、`akit bt`、指标

- **做什么**：同 fit 的 I203 和 I210：Admin API 上的 `/bittorrent/...`、事件流、`akit bt`、按分类和
  状态的指标；每个 tracker 的 announce 和 web seed 的状态（A288）、原地重新校验。
- **涉及**：`akit-bittorrent`、`akit-admin`、`akit`、`akit-observe`。
- **fit**：`admin/bittorrent.go`、`admin/btevents.go`、`cli/bt.go`、`bittorrent/{events,inspect,
  metrics}.go`；I203、I210。
- **状态**：done（2026-11-28）。见进度日志。自 akio 的 A287 和 A288 起（2026-11-29），种子的 tracker 带有其状态，重新校验原地进行，文件有优先级；自 akio 的 A320 起有顺序下载和每个文件已有的字节数；`akit bt rss` 随 I159 提供。

### I158 BitTorrent IX：页面

- **做什么**：同 fit 的 I204：客户端和 tracker 的页面，基于控制台机制（`akit_roles::pages`）和 I157
  的 API。
- **涉及**：`akit-bittorrent`、`akit-admin`。
- **fit**：workbench 的 BitTorrent 页面；I204。
- **状态**：done（2026-11-29）。见进度日志。页面随控制台的页面（I91）而来；本迭代在控制台后面提供页面调用的
  端点，并给助手加上 fit 的 BitTorrent 工具。

### I159 BitTorrent X：RSS 与实例共享的 tracker 存储

- **做什么**：同 fit 的 I207 和 I208：RSS 自动下载（`rss`），以及 tracker 在 Redis 中的 `store`；
  在读取 `media_auth` 之后（流媒体与媒体鉴权路线）支持私有 tracker 的 passkey。
- **涉及**：`akit-bittorrent`、`akit-config`。
- **fit**：`bittorrent/rss*.go`、`bittorrent/tracker/sharedstore`；I207、I208。
- **状态**：done（2026-11-29）：私有 tracker 的 passkey（`auth`，2026-11-28）、RSS 自动下载和 Redis 中的共享 tracker `store`。见进度日志。

### 集群管理

fit 的 I140–I150（其[集群指南](https://github.com/lesismal/fit/blob/main/docs/cluster.zh-CN.md)、
其[决定 033](https://github.com/lesismal/fit/blob/main/docs/decisions/033-cluster-management.zh-CN.md)、
其包 `cluster`、`admin/node.go` 和 `config/cluster.go`），分十二次迭代（[决定 041](decisions/041-cluster-management.zh-CN.md)）；
fit 的 I153（跨集群的助手）随 AI 助手路线进行，因为它需要该路线。一个设置了 `admin.cluster` 的 akit 管理其他 akit，即它的
成员：它把成员的 URL 和凭据保存在自己的存储中，轮询每个成员的状态，并在控制台的集群页面中展示它们，这些页面就是 I91 复制的
fit 工作台页面。成员尽量少改动：管理端使用成员已有的 API，即它的控制台或 Admin API。线上协议沿用 fit 的（决定 041）：成员的
`GET /node`、`/status` 和控制台登录的回答与 fit 的相同，管理端存储中的 `cluster` 分区就是 fit 的文档，因此 akit 和 fit
的成员可以共用任一种管理端，akit 与 fit 的管理端也能打开彼此的存储。默认关闭：没有 `admin.cluster` 就没有集群菜单，也不会
向外发起调用。

### I130 集群 I：配置中的 `admin.node_id`、`admin.cluster` 和 `admin.cluster_member`

- **做什么**：三者按 fit 的方式读取（`config/cluster.go`、`checkCluster`、`checkClusterMember`、节点 ID 的模式）：
  `admin.node_id`（1 到 64 个 `[A-Za-z0-9._-]` 字符，以字母或数字开头）；`admin.cluster`（`poll_interval` 10s、`timeout`
  10s，至少 1s；`max_nodes` 256，最多 10,000；`max_concurrency` 8，最多 256；`max_response_bytes` 4 MiB，16 KiB 到 64 MiB；
  `link_address`、`link_url`（wss，需与 `link_address` 同设）；`admins`，每个控制台用户只列一次，至多 64 个），需要
  `admin.console`；`admin.cluster_member`（`manager` 为 wss URL，`fingerprint` 为 64 个十六进制数字，`token`（`akite1.`，即
  fit 的 `fite1.` 改名，决定 037）或 `token_file`）。在运行它们的迭代（I131、I132、I139b）之前，`akit run` 拒绝每一项并
  指名。
- **完成标准**：fit 对这三者的 `config` 测试移植后通过；门禁的示例有效；字段用 `make v1-bless` 标记；参考文档重新生成。
- **涉及**：`akit-config`、`akit`、`tests/compat`、`docs/reference`。
- **fit**：`config/cluster.go`、`config/validate.go`；I140、I141、I149。
- **状态**：done（2026-11-27）。`akit_config::cluster`；`akit run` 拒绝 `admin.cluster` 和 `admin.cluster_member` 并指名其迭代
  （决定第 74 行）。见进度日志。

### I131 集群 II：成员需要什么

- **做什么**：在每个 akit 上实现 fit 的 I140：`GET /node`（以及控制台的 `/api/node`，I90 已转发）：节点 ID 只生成一次（随机
  UUIDv4），保存在存储的 `node` 分区（fit 的），或配置旁的文件（`akit.json` 旁的 `akit.node-id`），或由 `admin.node_id`
  给出；主机名、akit 与 akio 的版本、启动时间、运行中配置的版本、ETag、时间和来源、运行中的角色、schema 的版本和摘要，以及
  以 fit 的能力名列出 akit API 提供的功能；`GET /schema`。控制台登录已经回答 CSRF 令牌，I89 已按 fit 的方式放慢失败的登录。
- **完成标准**：fit 的 `admin/node_test.go` 移植后通过：有无存储时重启后 ID 不变，文件中的 ID 被并入存储，`admin.node_id`
  优先；能力只列出实际提供的；账户页面显示节点。
- **涉及**：`akit-admin`、`akit`（`run`）、`docs`。
- **fit**：`admin/node.go`；I140。
- **状态**：done（2026-11-27）。`akit_admin::node`。fit 的 `go_version` 回答为空（决定第 71 行）。见进度日志。

### I132 集群 III：管理端、它的成员及其状态

- **做什么**：以新 crate `akit-cluster` 实现 fit 的 I141：存储的 `cluster` 分区，即 fit 的文档（读取版本 1 到 3；akit 尚未
  用到的部分——分组、模板、发布、链接、角色——原样保留），更新版本的文档只读；成员有名字、标签、URL 和访问方式（`console`，
  遇 401 重新登录；`admin_api`，bearer token），凭据从不出现在回答或日志中，也只发给其成员；TLS 由系统根证书、CA PEM 或
  固定的 SHA-256（akio-tls 的 `pin_sha256`）校验；`http` 只允许回环地址。轮询器是一个独立线程，在 akio 的异步 HTTP 客户端
  上发起调用（规则 1），同时最多 `max_concurrency` 个成员，每个成员每 `poll_interval` 一次，读取 `/node`、`/status`，以及
  成员提供时的 `/config/check`，每次调用受 `timeout` 和 `max_response_bytes` 约束；登录退避和限速按 fit 的方式。控制台模块
  `cluster`：`GET/POST/PUT/DELETE /api/m/cluster/nodes[/<name>]`、`POST .../nodes/<name>/test` 和 `POST /api/test`（回答
  证书指纹，供人确认）、`GET /api/m/cluster/state`、`/audit` 和 `/me`；添加、修改和删除的审计日志。
- **完成标准**：fit 关于成员、轮询器和 API 的 `cluster` 测试针对替身成员移植后通过；一个管理端同时读取一个 akit 成员和一个
  fit 成员（fit 从源码构建），分别用密码和 token；错误的密码、不受信任的证书、不匹配的固定指纹和下线的成员能被区分；任何回答
  或日志中都不出现凭据；fit 管理端写的存储能在 akit 中打开，反之亦然。
- **涉及**：`akit-cluster`（新）、`akit-admin`（`console`）、`akit`（`run`）、`docs`。
- **fit**：`cluster/{cluster,members,poll,transport,probe,read,call,audit}.go`；I141。
- **状态**：done（2026-11-27）。在 akio 的 A277 之前，成员的证书由一次独立的探测读取；设置了用户角色的文档在 I139 之前
  只读。见进度日志。

### I133 集群 IV：集群页面、概览和节点页面

- **做什么**：fit 的 I142：控制台列出模块 `cluster`，工作台因而画出 I91 复制的集群菜单、概览和节点页面；成员页面经管理端
  读取成员（`GET /api/m/cluster/nodes/<name>/read/{node,status,versions,check}`，同时最多 8 个）；双语的
  `docs/guides/cluster.md`。
- **完成标准**：在浏览器中添加、测试、信任、编辑和删除一个成员；概览显示 I132 的每种故障并能恢复；两种语言。
- **涉及**：`akit-cluster`、`akit-admin`、`docs/guides`。
- **fit**：`cluster/read.go`、`app/workbench/web/cluster`；I142。
- **状态**：done（2026-11-27），随 I132 完成：模块的提供、读取、指南；已在浏览器中检查（概览、节点、成员页面）。菜单中
  后面的项在各自迭代之前回答 "no such endpoint"。见进度日志。

### I134 集群 V：从管理端打开成员自己的页面

- **做什么**：fit 的 I143：`/api/n/<member>/...` 带着保存的会话转发给成员，成员的 schema 从成员读取，写操作记入审计，schema
  不同的成员只读。
- **完成标准**：fit 的 `passthrough` 测试移植后通过；每个配置页面都能读取并保存 akit 和 fit 成员的配置。
- **涉及**：`akit-cluster`、`akit-admin`（`console`）。
- **fit**：`cluster/passthrough.go`；I143。
- **状态**：done（2026-11-27）。fit 成员的 `Fit-Config-Version` 和 `Fit-Dry-Run` 以 akit 的名字返回；它们只读打开
  （schema 不同）。见进度日志。

### I135 集群 VI：分组和对多个成员的操作

- **做什么**：fit 的 I144：按标签选择器或名字分组，带变量；对一个分组或一组选中成员的操作（重载、回滚、检查、按键、前缀或标签
  清除缓存、测试），有并发上限，按成员给出结果；`/api/m/cluster/groups`、`/ops`。
- **完成标准**：fit 的 `groups` 和 `ops` 测试移植后通过。
- **涉及**：`akit-cluster`、`akit-admin`（`cache`：按前缀清除，fit 的 `cache.prefix`）。
- **fit**：`cluster/{groups,ops}.go`；I144。
- **状态**：done（2026-11-27）。akit 的 `POST /cache/purge` 本已接受 `prefixes`；在 I138 提供 `/config/check` 之前，`check` 对
  akit 成员回答 `unsupported`。见进度日志。

### I136 集群 VII：模板

- **做什么**：fit 的 I145：模板拥有顶层成员和具名元素，有变量和顺序，每个成员有同步状态，可从成员导入，可比较两个成员；成员上的
  `PUT /node/managed`。
- **完成标准**：fit 的 `templates`、`render` 和 `sync` 测试移植后通过。
- **涉及**：`akit-cluster`、`akit-admin`（`/node/managed`）。
- **fit**：`cluster/{templates,render,sync,text,jsonv}.go`、`admin/managed.go`；I145。
- **状态**：done（2026-11-27）。akit 成员的密钥按其 API 回答的样子（已脱敏）比较（决定 041 第 8 点）；修改之后立即告知成员，
  一次一个刷新，没有 fit 的延迟。见进度日志。

### I137 集群 VIII：带健康门槛的发布

- **做什么**：fit 的 I146：发布计划（每个成员的差异和试运行、其 ETag），一次全部、滚动或金丝雀；每批之后有健康门槛（可达、
  重载成功、没有新的漂移、在一个时间窗内由 `/status` 的 `requests` 计算的 5xx 比例低于阈值）；门槛失败则回滚该批
  （带 `If-Match` 的 `/rollback/{n}`）；暂停、继续、中止；计划之后被改动的成员跳过；保存在存储中，重启后仍在。
- **完成标准**：fit 的 `rollouts` 测试移植后通过，成员有 akit 也有 fit。
- **涉及**：`akit-cluster`、`akit-admin`（`/status` 的 `requests`）。
- **fit**：`cluster/{rollouts,rollrun,rollsteer,rolldraft,rollapi}.go`；I146。
- **状态**：done（2026-11-27）。漂移门槛只用于列出 `config.check` 的成员（fit 成员；akit 成员从 I138 起）；从 akit 成员复制时
  每个目标保留自己的密钥；计划和执行各在自己的线程上（决定 041 第 9 点）。见进度日志。

### I138 集群 IX：漂移和告警

- **做什么**：fit 的 I147：相对模板和成员一致性检查的漂移（fit 的 `GET /config/check`，akit 在这里首次提供）；告警规则、
  webhook、静默。
- **完成标准**：fit 的 `alerts`、`alerteval`、`webhooks` 和 `drift` 测试移植后通过。
- **涉及**：`akit-cluster`、`akit-admin`（`/config/check`）。
- **fit**：`cluster/{alerts,alerteval,alertapi,webhooks,drift}.go`、`admin/drift.go`；I147。
- **状态**：done（2026-11-27）。akit 的检查从 `/status` 和 `/node` 的写出函数读取运行中的状态；规则按事件和自身的时间评估，而不是
  fit 的定时；webhook 签名在 `X-Akit-Signature` 中（决定 041 第 10 点）。见进度日志。

### I139 集群 X：用户、角色和审计日志

- **做什么**：fit 的 I148：按分组的角色（viewer、operator、admin）、`admin.cluster.admins`，每个端点都检查；每个操作的审计
  日志，可过滤，可导出为 JSON lines。
- **完成标准**：fit 的 `roles` 和 `audit` 测试移植后通过。
- **涉及**：`akit-cluster`。
- **fit**：`cluster/{roles,audit}.go`；I148。
- **状态**：done（2026-11-27）。管理端自身的控制台经集群模块把关；审计日志不带逐行差异（决定 041 第 11 点）。见进度日志。

### I139b 集群 XI：NAT 之后主动外连的成员

- **做什么**：fit 的 I149：`admin.cluster_member`；管理端的链接监听器（`link_address`）、注册 token（`akite1.`、`akitc1.`；
  线上使用 fit 的标签，按决定 038 的规则）、经链接承载的成员 Admin API。
- **完成标准**：fit 的 `link` 测试移植后通过；akit 成员能链接到 fit 管理端，反之亦然。
- **涉及**：`akit-cluster`、`akit-roles`（`linktoken`）、`akit`。
- **fit**：`cluster/{linkserver,linkmember,linkproto,enroll}.go`、`admin/clusterlink.go`；I149。
- **状态**：done（2026-11-28）。与 fit 的协议逐字节相同；令牌在 akit 与 fit 之间改写为成员自己的前缀；在 akio 的 A306 之前，Admin API
  经由回环一跳回答链接上的调用（决定 041 第 12 点；决定待定行 93）。见进度日志。

### I139c 集群 XII：跨成员的指标、日志和证书；`akit cluster`

- **做什么**：fit 的 I150：每次轮询得到的时间序列、成员日志的跟踪（成员上的 `GET /logs/recent`）、证书清单；CLI 中经管理端
  Admin API 使用的 `akit cluster`。
- **完成标准**：fit 的 `insight`、`logtail` 和 `adminapi` 测试移植后通过；CLI 能从头到尾驱动一次发布。
- **涉及**：`akit-cluster`、`akit-admin`（`/logs/recent`）、`akit`（`cluster`）。
- **fit**：`cluster/{insight,logtail,adminapi}.go`、`cli/cluster.go`、`admin/logsrecent.go`；I150。
- **状态**：done（2026-11-28）。采用 fit 的格式：`GET /logs/recent` 及其环形缓冲、时间序列、证书清单、游标，以及 Admin API 的
  `/cluster/...`（只在 Admin API 上，以 `Admin API` 身份行事）；`akit cluster` 也能读取 fit 管理端（决定 041 第 13 点）。见进度日志。


### AI 助手

fit 的 I124–I130 和 I152–I154（fit 的 [工作台中的 AI
助手](https://github.com/lesismal/fit/blob/main/docs/dev-plan.md#ai-assistant-in-the-workbench) 一章、它的
[决定 031](https://github.com/lesismal/fit/blob/main/docs/decisions/031-assistant.md)、它的包 `assistant`、`assistant/model`
和 `assistant/mcp`，以及 `config/assistant.go`），分十个迭代 I160–I169 完成（[决定 044](decisions/044-assistant.md)）。控制台
获得 fit 的助手：每个页面旁的对话面板，经进程内的 Admin API 读取运行中的 akit 在做什么、加以解释，并起草改动：写进打开的页面成为
未保存的草稿，或成为经过检查的提案，由人点击并确认后应用；没有人，什么都不会被应用。它是其设置所指定的模型 API 的客户端（带密钥的
托管 API、本地服务器，或本 akit 自己的 `llm.proxy`），自己不是模型；它的 MCP 服务器让外部代理使用同样的工具。页面是 fit 工作台的
模块 `ai`，I91 已随其余页面复制过来；线上协议是 fit 的（决定 044 第 3 条）：模块的 API、对话的 Server-Sent Events、存储的 `assistant`
分区及其同级分区，以及 MCP 协议，使页面不改即可运行，存储可在 akit 与 fit 之间迁移，任一方的 MCP 客户端都能连上两者。默认关闭：
没有 `admin.assistant` 就没有模块 `ai`，什么都不会发往任何地方。测试只与在端口 0 上的模型 API 替身通信，从不调用真实 API、
从不使用真实密钥。

### I160 助手 I：配置中的 `admin.assistant`、存储中的设置和密钥、模块 `ai`

- **做什么**：决定 044。按 fit 的字段、默认值、上限和检查读取 `admin.assistant`（`config/assistant.go`：八种 `providers`、
  `default_model`、`params`、`limits`、`data`、`users`、`default_level`、`mcp`），它需要 `admin.console`，不再以"尚不支持"
  拒绝。新 crate `akit-assistant`：设置在"设置"页保存之前取自 `admin.assistant`，此后取自存储（分区 `assistant`，fit 的
  `{"settings", "keys"}`）；密钥只写一次、遮掩显示，从不应答、记录日志或导出。控制台模块 `ai` 由 `admin.console` 在配置本身的
  模块旁创建（`GET /api/workbench` 列出它），带 `GET` 和 `PUT /api/m/ai/settings`（无存储时 409，版本过期时 412，按路径给出
  fit 的错误）。
- **完成标准**：fit 的 `config/assistant_test.go` 和 `assistant/assistant_test.go` 中设置部分的测试移植后通过；密钥不出现在
  任何应答、日志行或导出中；fit 写入了该分区的存储在 akit 中打开时带着其设置和密钥，反之亦然；兼容性闸门的示例有效；字段以
  `make v1-bless` 标记；参考文档重新生成。
- **涉及**：`akit-config`、`akit-assistant`（新）、`akit-admin`（`console`）、`akit`（`run`）、`tests/compat`、`docs`。
- **fit**：`config/assistant.go`、`assistant/assistant.go`；I124。
- **状态**：done（2026-11-28）。`akit_config::assistant`、crate `akit-assistant`；分区与 fit 自己的代码双向核对过
  （`tests/fitassistant`）。见进展日志。

### I161 助手 II：模型客户端和提供方测试

- **做什么**：在 akio-http 的异步客户端上（规则 1）、在监听器的 engine 上实现 fit 的 `assistant/model`：每种 kind 的请求
  （系统提示、消息、工具、参数）以及流式应答（SSE；Ollama 为 NDJSON），边到达边解析为文本、思考和工具调用，并记下 API 计数的
  用量；按 fit 的上限约束（一行或一个事件 1 MiB、应答 `max_stream_bytes`、64 个工具调用、失败应答的消息 8 KiB），并受提供方的
  连接、首字节、空闲和总超时约束；只在尚未取得任何应答、且只在连接失败或关闭时立即重试（待定决定第 100 行）；取消会关闭该调用的
  连接；密钥只经 https 或发往回环地址，在每个错误中遮掩。`llm_proxy` 走回环上 `llm.proxy.api` 的端口，固定其证书。
  `POST /api/m/ai/providers/test`（同时 4 个，列表 15 s，调用 30 s）。
- **完成标准**：fit 的模型测试（`codec`、`kinds`、`edge`、`call`）移植后，对端口 0 上各 API 的替身通过，每种 kind 的工具调用
  往返一次；`llm_proxy` 提供方经 akit 自己的 `llm.proxy`、hub 和上游为替身的 node 得到应答；慢、断开或超大的流被约束并失败；
  密钥不出现在任何错误中。
- **涉及**：`akit-assistant`、`akit-admin`、`docs`。
- **fit**：`assistant/model`、`assistant/internal/fakeapi`；I124。
- **状态**：done（2026-11-28）。`akit_assistant::model`、`akit_assistant::standin`；`llm_proxy` 提供方在 `llm.proxy` 的 API
  实际绑定的端口上调用。见进展日志。

### I162 助手 III：对话和读取工具

- **做什么**：fit 的 I125：代理循环及其上下文（系统提示、页面上下文、截断结果和总结早期轮次的预算、`ask_user`）；工具注册表和
  读取工具，在助手自己的线程池上对进程内的 Admin API 运行；对每个结果脱敏；为 `log_tail` 提供 akit 自身日志的有界环；
  `POST /api/m/ai/chat` 以 Server-Sent Events 应答 fit 的事件，浏览器未取走的字节超过水位时暂停模型的流（待定决定第 102 行）；
  `POST /api/m/ai/chat/stop`；按用户保存在存储分区 `assistant.chats.<hash>` 中的会话，有上限；`GET /api/m/ai/tools` 和
  `/conversations`。
- **完成标准**：fit 的对话和读取工具测试移植后，对脚本化的模型替身通过；没有秘密到达记录下的请求；读得慢的浏览器约束长应答的
  内存；面板在浏览器中可用。
- **涉及**：`akit-assistant`、`akit-admin`、`akit-observe`（日志环）、`docs`。
- **fit**：`assistant/{chat,prompt,registry,tools_read,redact,conversations,admincall}.go`；I125。
- **状态**：done（2026-11-28），`log_tail`、`access_log_sample` 和 `adapt_convert` 拆到 I162b。见进展日志。

### I162b 助手 III b：日志工具和转换器

- **做什么**：fit 的 `log_tail`，基于 I139c 为 `GET /logs/recent` 保留的 akit 自身日志环（1000 条、每条 2 KiB，按日志器、级别和文本，
  受 `data.send_logs` 控制）；
  `access_log_sample`，读访问日志文件的末尾（512 KiB，受 `data.send_access_log` 控制）；`adapt_convert`，经 `akit adapt` 的转换器。
- **完成标准**：fit 这三个工具的测试移植后通过；相应设置关闭时日志的任何内容都不到达模型。
- **涉及**：`akit-assistant`、`akit-admin`、`docs`。
- **fit**：`assistant/tools_read.go`、`logs/ring.go`；I125。
- **状态**：done（2026-11-28），基于 I139c 的 `akit_observe::logger::ring`。见进展日志。

### I163 助手 IV：提案、级别和审计日志

- **做什么**：fit 的 I126：提案工具把步骤加到每个会话唯一的待定提案中，带 `.conf`、YAML 和 JSON 三种格式的差异及其校验；
  对话框确认之后的"应用"以该用户身份、带 `If-Match` 经进程内 Admin API 执行（`PUT /config/text?members=`、
  `/config/reconcile`、`/rollback/{n}`、`/cache/purge`）；每次调用工具和应用都检查级别；审计日志在存储分区 `assistant.audit`；
  `/api/m/ai/proposals` 和 `/audit`。
- **完成标准**：fit 的提案、应用和审计测试移植后通过。
- **涉及**：`akit-assistant`、`akit-admin`、`docs`。
- **fit**：`assistant/{proposals,apply,audit,jsontree,linediff}.go`；I126。
- **状态**：done（2026-11-28）。应用的变更经 `akit_assistant::Api::change` 交给控制线程，助手不等待其应答；见进展日志。

### I164 助手 V：技能

- **做什么**：fit 的 I127：技能格式（带 front matter 的 Markdown），以 akit 的名字内嵌 fit 的内置技能，用户技能在存储分区
  `assistant.skills`，"技能"页的 API，`/name`、技能目录和 `skill_load`。
- **完成标准**：fit 的技能测试移植后通过。
- **涉及**：`akit-assistant`、`docs`。
- **fit**：`assistant/{skills,skillstore,chatskill}.go`、`assistant/skills`；I127。
- **状态**：done（2026-11-28）。用到 akit 尚无工具的内置技能，待 I167–I169 带来这些工具后即可运行；见进展日志。

### I165 助手 VI：问 AI、迁移和审查

- **做什么**：fit 的 I128（页面上的按钮是 I91 复制的；服务端对它们所发内容的上限）和 I129：`migrate` 先经 `akit adapt` 的
  转换器，`security-review`，评测集由 `make assistant-eval` 对环境指定的模型运行、从不在 CI 中运行，CI 中对录制的应答运行。
- **完成标准**：fit 的评测和迁移测试移植后对录制的应答通过。
- **涉及**：`akit-assistant`、`akit-config`（`adapt`）、`Makefile`、`docs`。
- **fit**：`assistant/{eval_test,migrate_test,eval_check_test}.go`、`assistant/testdata/eval`；I128、I129。
- **状态**：done（2026-11-28）；见进展日志。

### I166 助手 VII：MCP 服务器

- **做什么**：fit 的 I130：`admin.assistant.mcp`，控制台地址上的 `/mcp`（Streamable HTTP，fit 的协议修订版），注册表的工具、
  作为提示的技能，以及作为资源的配置、状态、版本、schema 和参考文档（`akit://`，待定决定第 101 行）；MCP 令牌以哈希保存在存储分区
  `assistant.mcp` 中，带其级别、地址和上限；审计日志的来源 `mcp`。
- **完成标准**：fit 的 `assistant/mcp` 测试移植后通过；一个该协议的 MCP 客户端能列出并调用 akit 和 fit 的工具，经 MCP 提出的
  提案只在控制台中应用。
- **涉及**：`akit-assistant`、`akit-admin`、`docs`。
- **fit**：`assistant/mcp`；I130。
- **状态**：done（2026-11-28）；见进展日志。

### I167 助手 VIII：在页面上编辑

- **做什么**：fit 的 I154：级别 `edit`，`page_get`、`page_edit` 和 `page_revert` 经对话流发给打开的页面，由
  `POST /api/m/ai/chat/page` 应答；从不提交。
- **完成标准**：fit 的页面工具测试移植后通过；页面在浏览器中画出草稿。
- **涉及**：`akit-assistant`、`docs`。
- **fit**：`assistant/pagetools.go`；I154。
- **状态**：done（2026-11-28）；见进展日志。

### I168 助手 IX：媒体库的工具和技能

- **做什么**：在 akit 的媒体库（I140–I149）上实现 fit 的 I152：`media_library_search`、`media_item_get`、`channels_status`、
  `playback_sessions` 和媒体提案工具，技能 `vod-setup`、`channel-scheduler`、`library-health` 和 `playback-troubleshoot`。
- **完成标准**：fit 助手的媒体测试移植后通过。
- **涉及**：`akit-assistant`、`akit-media`、`docs`。
- **fit**：`assistant/{tools_media,proposals_media}.go`；I152。
- **状态**：done（2026-11-29）；见进度日志。

### I169 助手 X：跨集群

- **做什么**：在 `akit-cluster` 上实现 fit 的 I153：`cluster_members`、`cluster_templates`、`cluster_rollouts`，读取工具经
  管理端会话的 `member` 参数，提案工具成为由人在集群页面上启动的发布计划和操作；助手级别与管理端角色取较窄者；管理端的
  `GET /api/m/cluster/me` 应答用户的助手级别（此前为空）。`cluster_metrics`、`cluster_log_tail` 和 `cluster_certs` 读取 I139c
  的时间序列、日志和清单，在它之前应答尚无。
- **完成标准**：fit 的 `assistant/cluster_test.go` 移植后对成员替身通过。
- **涉及**：`akit-assistant`、`akit-cluster`、`docs`。
- **fit**：`assistant/tools_cluster.go`、`cluster/assistant.go`；I153。
- **状态**：done（2026-11-29）；见进展日志。

### 同步（Sync）

fit 的 I163–I194 和 I211–I222（其[决定 036](https://github.com/lesismal/fit/blob/main/docs/decisions/036-sync.md)、
包 `sync` 和 `config/sync.go`）：把记录从源经过转换送到目标的管道，像 Filebeat、Canal、Debezium 和 DataX
那样，用检查点证明至少一次的投递。fit 的原则同样约束 akit，并按其顺序：不丢数据（只有每个目标都确认了到某个
位置为止的每条记录，才保存这个位置，且从不落在事务中间）；一切有界（队列按记录数和字节数，批次按记录数、
字节数和时间）；不在 I/O 线程上（规则 1：管道的分发器运行在自己的线程上，检查点文件在那里写，连接器的网络走
akio 的异步客户端）；线协议用 Rust 自己实现，不用驱动（需要时规则 20 要求写决定说明）；一种记录模型，采用 fit
的规范 JSON 形式，使记录、检查点和死信在 fit 和 akit 中读起来相同；默认关闭。新 crate `akit-sync` 包含运行时和
测试用连接器；每类连接器开始时各有自己的 crate（如 `akit-sync-mysql`），这样处理不同连接器的会话不会改动同样
的文件。

迭代与 fit 的一一对应，按 fit 的顺序。每个迭代开始时在这里根据 fit 的章节写全；其余的在表中。fit 的基准测试
（其 I193 和 I222 中的基准部分）属于维护者的基准任务（规则 30）：对应的迭代移植测试框架，运行留给那些任务。

| akit | fit | 内容 |
| --- | --- | --- |
| I170 | I163 | 决定 036；记录、管道和检查点 |
| I171 | I164 | 内置转换 |
| I172、I172b | I165、I165b | 同步的 WASM 插件：转换、编解码器和连接器，基于 akio-wasm |
| I173 | I166 | 文件作为源和目标 |
| I174 | I167 | 批处理作业，如 DataX 那样运行 |
| I175 | I168 | Elasticsearch 和 OpenSearch 作为目标 |
| I176 | I169 | Elasticsearch 和 OpenSearch 作为源 |
| I177 | I170 | ClickHouse 作为目标和源 |
| I178 | I171 | HTTP 作为源和目标 |
| I179 | I172 | MySQL 客户端：连接、认证和查询 |
| I180 | I173 | MySQL binlog：事件和值 |
| I181 | I174 | MySQL 和 MariaDB 作为源 |
| I182 | I175 | MySQL 快照及其到 binlog 的交接 |
| I183 | I176 | MySQL 和 TiDB 作为目标 |
| I184 | I177 | PostgreSQL 客户端 |
| I185 | I178 | PostgreSQL 作为源 |
| I186 | I179 | PostgreSQL 快照 |
| I187 | I180 | PostgreSQL 作为目标 |
| I188 | I181 | MongoDB 客户端：BSON 和 OP_MSG |
| I189 | I182 | MongoDB 作为源 |
| I190、I190b | I183、I183b | MongoDB 作为目标；统一的 MongoDB 连接参数 |
| I191 | I184 | Kafka 客户端 |
| I192, I192b | I185 | Kafka 作为源和目标；其变更事件编解码器和经 TiCDC 接入 TiDB |
| I193 | I186 | Redis 作为源和目标 |
| I194 | I187 | S3 及兼容存储作为源和目标 |
| I195、I195b | I188、I188b | Admin API 和 `akit sync`；连接测试 |
| I196 | I189 | 指标、日志和死信 |
| I197 | I190 | 控制台的同步页面 |
| I198 | I191 | 写入事务型目标的恰好一次 |
| I199 | I192 | 互操作与恢复矩阵 |
| I200 | I193 | 基准测试框架（运行属于维护者） |
| I201 | I194 | 同步的文档和示例 |
| I202 | I211 | RabbitMQ 作为源和目标 |
| I203 | I212 | NATS JetStream 作为源和目标 |
| I204 | I213 | Apache Pulsar 作为源和目标 |
| I205 | I214 | MQTT 作为源和目标 |
| I206 | I215 | SQL Server 客户端：TDS、认证和查询 |
| I207 | I216 | SQL Server 作为源 |
| I208 | I217 | SQL Server 作为目标 |
| I209 | I218 | Doris 和 StarRocks 作为目标和源 |
| I210 | I219 | Loki 和 OpenTelemetry 日志作为目标 |
| I211 | I220 | InfluxDB 和 TDengine 作为目标 |
| I212 | I221 | 向量数据库作为目标：Milvus 和 Qdrant |
| I213 | I222 | 矩阵的第二轮和文档 |

### I170 同步 I：记录、管道和检查点

- **做什么**：在新 crate `akit-sync` 中实现 fit 的决定 036 和 I163：记录及其类型化的值，带 fit 的规范 JSON
  形式；配置中的 `sync`（`state_dir` 和 `pipelines`：源、转换、目标、`mode` 取 `stream` 或 `once`、`on_error`
  取 `stop`、`skip` 或 `dead_letter`、队列和批次的上限、`retry`、`checkpoint_interval`），和其他部分一样严格
  读取，其连接器是注册表中 `sync.sources`、`sync.sinks` 和 `sync.transforms` 的模块；运行时：源向队列送记录，
  转换依次执行，每个目标按记录数、字节数和时间分批并确认；确认推进一个由连续位置构成、从不落在事务中间的水位；
  检查点写入 `<state_dir>/<pipeline>.json`（临时文件、`fsync`、重命名），至多每 `checkpoint_interval` 一次，
  以及管道停止时，管道从它开始；带退避的重试，然后按 `on_error` 处理；`generate` 源以及 `memory` 和 `stdout`
  目标；由 `akit run` 运行的 `sync` 角色（I100 的宿主），重载只添加、移除和重启设置有变化的管道。每个管道一个
  分发线程，会阻塞的源和目标各自在自己的线程上；不在任何 I/O 线程上。
- **完成标准**：移植的 fit 的 I163 `sync` 测试通过：记录从 `generate` 送到两个目标，检查点是两者都确认的最小值；
  目标在批次中途失败、写入与检查点之间崩溃、以及在 fit 的六个命名点崩溃，都不丢数据，只重放检查点之后的记录；
  检查点从不落在事务中间；队列满时源停止，目标停滞时内存不超过上限；`once` 在源结束时停止并写好检查点；
  `dead_letter` 写入记录及其错误；重载只重启有变化的管道。akit 能读 fit 的检查点文件，fit 能读 akit 的。
- **涉及**：`akit-sync`（新）、`akit-config`（`sync`）、`akit-roles`、`akit`、`tests/compat`、`docs/reference`。
- **fit**：`sync/record.go`、`json.go`、`pipeline.go`、`checkpoint.go`、`connector.go`、`deadletters.go`、
  `config/sync.go`；I163。
- **状态**：已完成（2026-11-29）；见进度日志。

### I171 同步 II：内置转换

- **做什么**：fit 的 I164：`filter`、`route`、`fields`、`key`、`cast`、`mask` 和 `envelope`，每个都是
  `sync.transforms` 的模块，按顺序串联，一条链只复制记录一次；由前面的转换移除的字段构造的 `key` 在检查配置时
  拒绝。
- **完成标准**：移植的 fit 的 `sync/transform_test.go` 通过。
- **涉及**：`akit-sync`、`docs/reference`。
- **fit**：`sync/transform*.go`；I164。
- **状态**：已完成（2026-11-29）。

### I172 同步 III：同步的 WASM 插件

- **做什么**：fit 的 I165，以及其 I165b 中不属于基准的部分：转换、编解码器、源和汇 `wasm`，各为一个
  WebAssembly 插件，运行在 akio-wasm 的 `InstancePool`（akio ADR-125）上，从不在 I/O 线程上。宿主模块
  `akit_sync` 与请求 ABI 的 `akit` 并列，即 fit 的 `fit_sync` 按决定 037 改名 fit 请求 ABI 的方式改名（导出
  `akit_sync_transform`、`akit_sync_decode`、`akit_sync_encode`、`akit_sync_poll`、`akit_sync_write`、
  `akit_sync_form`；不保留 fit 的别名）；其宿主函数（`input`、`record_emit`、`records_emit`、`fail`、`output`、
  `checkpoint`、`http_request`、`http_response`、`http_header`、`sleep`），以及同步调用中请求 ABI 的
  `request_get(5)` 和 `log`。与逐条接口并列的批量接口（`BatchTransform`、`Transform::as_batch`），分发器把手头
  的记录一次一个转换地送过各个转换（fit 的 `stages`）；转换的记录拆成每次 `batch_records` 条的调用，同时在
  `instances` 个实例上运行，失败的调用使其每条记录失败，交由 `on_error` 处理。`Codec` 和命名空间
  `sync.codecs`（`Registry` 的一项），其 `wasm` 等待接收编解码器的连接器（I173）。源的一次轮询是一个整体（其
  记录的事务和位置被清除，下一个检查点放在最后一条上）；汇中最早失败的记录作为其 `WriteError` 的下标。连接器
  的 HTTP 走 akio 的异步客户端，运行在角色的引擎上（`Registry::engine`），只到 `allow_hosts` 列出的主机，插件的
  调用在池的线程上于其截止时间内等待；转换或编解码器的插件不得使用 HTTP 和 `sleep`。每次调用在时间（会陷入的
  截止时间）、内存、交回的字节数和响应交给它的字节数上都有上限。fit 的二进制记录形式（`akit_sync::binary`，与
  fit 的 `sync/binary.go` 逐字节相同），由 `akit_sync_form` 按插件协商，交回的记录从一份副本中读取，原样交回的
  部分取自批次中的记录。`akit-config` 中的 `wasm` 参数（`sync/wasm.rs`）；fit 的测试插件由
  `tools/plugin-guest.sh` 为 akit 的 ABI 构建（`crates/akit-sync/tests/guests/sync-akit.wasm.gz`）。
- **完成标准**：移植的 fit 的 `plugin/wasm/sync_test.go`、`syncabi_test.go`、`syncbinary_test.go` 和
  `sync/binary_test.go` 通过，fit 客户端插件的每个测试在两种形式下各跑一遍：转换在一次或分在多个实例上的多次
  调用中丢弃、修改、拆分和路由记录，每个部分和值原样往返；编解码器从文件读取自己的行格式并写回；源把分页的
  HTTP API 读入一个把记录回发的汇插件，重启后从检查点继续；超时、超内存、陷入或访问不允许的主机的插件使批次
  失败，在 `on_error: stop` 下停止管道，检查点保持不动；每种误用 ABI 的方式只使其调用失败，从不影响进程。
- **涉及**：`akit-sync`（`wasm`、`binary`、`stages`、`connector`）、`akit-config`（`sync/wasm.rs`）、
  `tools/plugin-guest.sh`、`tests/compat`、`docs/reference`。
- **fit**：`plugin/wasm/sync.go`、`syncmodules.go`、`plugin/wasm/guest/sync.go`、`plugin/wasm/testdata/sync`、
  `sync/binary.go`、`sync/stages.go`、`sync/codec.go`（接口）；I165、I165b。
- **状态**：已完成（2026-11-29）；见进度日志。akio 请求 A327（单独停止池中的一个任务）有临时方案。

### I172b 同步 III b：WASM 转换的基准

- **做什么**：fit 的 I165b 的基准部分，属于维护者（规则 30）：akit 版的 `BenchmarkSyncTransform`，一个改写命名
  空间的 `wasm` 转换对照做同样事的内置 `route`，按每条记录计，批大小 64 和 256，一个和四个实例，二进制形式和
  JSON，含宿主每条记录的分配次数；以及经过它的管道。基准需要时加入 TinyGo 和 Rust 客户端插件（fit 的 I165b 决定
  1-5、10、11）。
- **完成标准**：基准主机的数字记入基准状态表，对照 fit 的（其 I165b 的决定 14：差距被接受，插件用于内置转换做
  不到的事）。
- **涉及**：`akit-sync`（一个基准）、`bench/`。
- **fit**：`plugin/wasm/sync_test.go`（`BenchmarkSyncTransform`）；I165b。
- **状态**：测试框架已完成（2026-12-01；决定 349-350）：`akit-sync` 的基准 `sync_transform`
  （`cargo bench -p akit-sync --features bench --bench sync_transform`）和
  [`bench/sync-transform.sh`](../bench/README.zh-CN.md#wasm-转换的开销)，它在基准主机上运行该基准和 fit 的
  `BenchmarkSyncTransform`。运行及其数字记入[基准状态](#基准与优化状态)属于维护者（规则 30）。插件只用 fit 的 Go
  构建：TinyGo 和 Rust 客户端插件等到需要它们的运行再加。

### I173 同步 IV：文件作为源和目标

- **做什么**：fit 的 I166，放在新的 crate `akit-sync-file` 里，这是第一个连接器 crate：源 `file` 跟踪路径和
  通配符，每个 `scan_interval` 扫描一次；每个文件由其设备号、inode 和前 `fingerprint_bytes` 字节的指纹
  （FNV-1a）识别，因此重命名会被跟随，复用的 inode 视为新文件；截断让文件从头读起，截断前做的副本从原文件读到
  的位置接着读（原文件的头部、偏移和键保留一段时间），读取中被删除的文件先读完；行最长 `max_line_bytes`，超过
  的截断并计数；不完整的最后一行保留到它结束或 `close_after` 过去；按起始模式合并多行事件；同时最多打开
  `max_open_files` 个、知道 `max_files` 个文件；检查点是每个文件的标识、指纹、偏移和键，与 fit 的逐字节相同；
  记录的键是文件的设备号、inode、首行的哈希和该行的偏移。目标 `file` 把记录写成行（编解码器或模板），经由进程
  的日志文件（akit-observe 的文件汇，I81：轮转、保留、gzip），一批写入并 sync 之后才确认
  （`LogFile::write_sync`）。编解码器 `line`、`json` 和 `csv` 放在 `akit-sync` 里，供每个接收编解码器的连接器
  使用；连接器的 `codec`（这些、`wasm` 或注册表中的一个）由 akit-config 读取（`sync/codec.rs`），连接器的
  参数在 `sync/file.rs`。连接器 crate 通过各自的 `register` 加入角色的模块，由 `akit::sync_registry` 调用；
  `akit run` 用它们运行这个角色。
- **完成标准**：fit 的 `sync/file` 测试和 `sync/codec_test.go` 移植后通过：跨重命名轮转、复制再截断和删除的
  跟踪，在随机位置崩溃，不丢行也不重复行；一万个文件在最多 64 个同时打开时读完；超长的行被截断并计数；目标像日志
  一样轮转；文件目标写出的记录能被文件源读回。fit-examples 中使用文件的同步配置通过 `akit validate`，或只因其他
  字段失败。
- **涉及**：`akit-sync-file`（新）、`akit-sync`（`codec.rs`、`Registry::source_of`、`sink_of`、
  `codec_of`、`role`）、`akit-config`（`sync/file.rs`、`sync/codec.rs`）、`akit-observe`
  （`Files::process`、`LogFile::write_sync`）、`akit`、`tests/compat`、`docs/reference`。
- **fit**：`sync/file`、`sync/codec.go`；I166。
- **状态**：done（2026-11-29）；见进展日志。

### I174 同步 V：批处理作业，如 DataX 那样运行

- **做什么**：fit 的 I167。`mode: "once"` 的流水线就是一个作业：能把快照切分的源（`Chunker`，
  `Source::chunker`）在作业开始时规划它的分块，计划保存在检查点里，分块每次读 `job.max_parallel` 个（默认 4，
  最多 256），每个在作业自己的读取线程上；能接受并行写入的目标（`Sink::parallel_writes`）得到同样多的写入者，
  分块的记录交给读它的读取者对应的写入者，其他记录交给按键的 FNV-1a 哈希选出的写入者。作业的位置与 fit 的相同
  （`{"done": "0-41,43", "at": [...]}`），由分块的最后一条记录和每 100 条中的一条携带，因此经过水位线，只有
  当每个目标都拿到某个分块的全部记录时，该分块才算完成；快照记录不带事务。进度（`started`、`finished`、
  `read`、`written`、`failed`、`rows`、`eta`、`chunks_done` 和计划）是检查点的 `job`，与 fit 的逐字节相同，
  既读也写；状态实时显示它，作业等待时显示 `next`。完成的作业不会自己再运行；调度（`job.schedule`，cron 的五个
  字段或描述符，在 `job.time_zone` 中）或 `akit sync run` 启动一个新作业，分块的源从头开始，其他源从上次结束
  的地方开始；运行从不重叠，错过的时间不补，中断的作业立即继续。`akit sync run [-c config]... [--once]
  <pipeline>` 单独运行一条流水线，并按 fit 的退出码退出。`generate` 源的 `chunk_records` 切分它的记录，
  `memory` 目标接受并行写入，用于试用作业。
- **完成标准**：fit 的 `sync/job_test.go`、`internal/cron` 的测试和 `cli` 的 `TestSyncRun` 移植后通过：一个
  分块复制一百万条记录的作业，在六个崩溃点之一被中途杀掉，重启后完成，不重读已完成的分块；并行目标的每个写入者
  各自得到一个读取者的连续键；比一批更小的队列仍能完成；失败的记录被计数，完成的作业直到被要求才再次运行；由假
  时钟驱动的调度从不重叠；命令按 fit 的方式以 0、3（带失败记录数）、1 或 2 退出；`job` 和 `chunk_records` 被
  读取，检查点的 `job` 与 fit 的字节相同。
- **涉及**：`akit-sync`（新的 `job.rs`：进度、分块的读取者、区间、写入通道、`Clock`；`connector.rs`：
  `Chunker`、`Chunk`、`Sink::parallel_writes`；`pipeline.rs`：每个目标的写入者、检查点中的进度；
  `runtime.rs`：作业的开始、调度、`run_pipeline`；`checkpoint.rs`；`testconn.rs`）、`akit-config`
  （`sync.rs`：`Job`、`chunk_records`；新的 `sync/cron.rs`）、`akit`（`sync_cli.rs`：`akit sync run`）、
  `tests/compat`、`docs/reference`。
- **fit**：`sync/job.go`、`sync/connector.go`（`Chunker`、`ParallelSink`）、`internal/cron`、`cli/sync.go`；
  I167。
- **状态**：done（2026-11-30）；见进展日志。

### I175 同步 VI：Elasticsearch 和 OpenSearch 作为目标

- **做什么**：fit 的 I168，放在新 crate `akit-sync-elasticsearch` 里：目标 `elasticsearch`（OpenSearch 也用它，
  靠根端点的 `version.distribution` 区分）通过 akio 的异步 HTTP 客户端用 `_bulk` 写记录，运行在角色的引擎上
  （`Registry::engine`），没有引擎时（`akit sync run`，fit 的决定 13）在目标自己的、首次写入时创建的引擎上；
  写入者的线程等待应答，它的 `Ctx` 结束后即放弃。插入和更新是把行作为普通 JSON 文档 `index`（或 `create`，
  409 算已写入），删除是 `delete`（404 算已写入），DDL 被确认但不写；`_id` 是键（单个值的文本，多个值用 `:`
  连接并转义 `\` 和 `:`，字节用 base64，最多 512 字节），索引是命名空间或模板（`{namespace}`，提交时间在
  `time_zone` 中的 `yyyy`、`yy`、`MM`、`dd`、`HH`）；`routing` 取行或键的一个字段，`pipeline` 放在 bulk 的 URL 上；
  动作行按 Go 的 `json.Marshal` 写 fit 的方式写出，所以 bulk 与 fit 的字节相同。每个 bulk 最多
  `max_request_bytes`（8 MiB），应答用 `filter_path` 读取，最多 64 MiB。读取每一项的结果：429 和 5xx 单独重发，
  退避从 200 ms 翻倍到 30 s，同一文档在批中后面的项随之重发；429 持续多久就等多久（背压；持续时每 30 s 警告一次），
  5xx 五次；其他拒绝（映射错误）是该记录上的永久错误，`on_error` 立即处理；整个 bulk 的 429 同样等过去。`urls`
  轮流使用（连接错误、超时、502、503、504 时故障转移）；基本认证或来自环境变量的 API key（OpenSearch 拒绝
  API key），TLS 支持 `ca_file`、`cert_file` 和 `key_file`、`server_name`，校验不能关闭；每个请求受 `timeout`
  限制（连接最多 10 s）。目标接受并行写入（I174）。参数在 akit-config 中读取（`sync/elasticsearch.rs`）；
  源 `elasticsearch` 在 I176 之前仍以“尚不支持”拒绝（I176 已完成）。
- **完成标准**：fit 的 `sync/elasticsearch` 目标测试移植后对着替身集群通过（插入、更新和删除重放后收敛；一个坏
  文档只让它自己的记录永久失败；重发的项保持文档最后一次写入在最后；持续的 5xx 让写入在其记录处失败；bulk 和
  项的 429 被等过去，持续时警告，由流水线停止结束；故障转移和按大小切分 bulk；OpenSearch 的 API key 被拒绝；
  流水线不重试地跳过被拒绝的文档；连接和 bulk 的失败），TLS 选项对着 akio 的 TLS 服务器通过，fit 的互操作测试
  （`test/sync`）移植并 `#[ignore]`，在 `AKIT_SYNC_ES_URL` 和 `AKIT_SYNC_OS_URL` 指定的真实集群上运行。
- **涉及**：`akit-sync-elasticsearch`（新）、`akit-config`（`sync/elasticsearch.rs`、`sync.rs`）、`akit`
  （`sync_registry`）、`tests/compat`、`docs/reference`。
- **fit**：`sync/elasticsearch`（`client.go`、`sink.go` 及其测试）、`test/sync/elasticsearch_test.go`；I168。
- **状态**：done（2026-11-30）；见进展日志。

### I176 同步 VII：Elasticsearch 和 OpenSearch 作为源

- **做什么**：fit 的 I169，放在 `akit-sync-elasticsearch` 里，与 I175 共用 `Conn`：源 `elasticsearch` 读取一个
  索引模式（名字、别名、模式，或用逗号连接的多个）的文档。先通过时间点（point in time）用 `search_after` 读快照，
  排序依据是 `_shard_doc`（Elasticsearch，7.12 及以后）或 `_id`（OpenSearch，2.4 及以后，它在
  `/_search/point_in_time` 打开时间点并返回 `pit_id`；`_count` 表明没有匹配的索引时按空读取）；然后，如果
  `cursor` 指定了字段（date、date_nanos、数字或 keyword，从 `_mapping/field` 得知，没有索引映射它时每次轮询再问），
  每隔 `poll_interval` 按它轮询：`gte` 上次的值，排除在该值上已读的 `_id`（`must_not` `ids`），同一值上超过
  `MAX_EQUAL_IDS`（1,000）个时，其余的通过一个时间点一次读完；日期游标的轮询落后集群的 `now` `delay`（2 s，按整秒）。
  `snapshot` 为 `pit`（全部文档，然后从快照前询问的游标最大值开始轮询）、`cursor`（只读有游标的文档，按其顺序，
  可续读）或 `none`。记录的命名空间是文档的 `_index`，键是 `{"_id": ...}`，after 是按 `json` 编解码器规则
  （`parse_plain`，I173）读出的 `_source`；快照记录是插入，轮询到的是更新（`_version` 为 1 时为插入），日期游标的
  值是它们的提交时间。删除看不到：`deleted_field` 把文档变成删除。检查点与 fit 的字节相同：没有游标时为
  `{"done":true}`，有游标时为 `{"cursor":<最后的排序值>,"ids":[...],"past":true}`。在没有游标的作业（mode `once`）
  中，源是 `Chunker`（I174）：按 `_count` 每 `chunk_documents`（100,000）个文档一个分块，最多 1,024 个，每个分块是
  `_id` 哈希的一个切片，用自己的 scroll 读。每页 `page_size`（1,000，最多 10,000）个文档，应答超过
  `max_page_bytes`（8 MiB）时减半，低于其四分之一时加倍回去；应答超过客户端的 64 MiB 时以一半重新请求；429 用目标的
  退避等过去；搜索超时或某个分片失败则运行失败；时间点和 scroll 保持 `keep_alive`（5 m），结束或失败时关闭，
  关闭有自己的 10 s 期限。参数在 akit-config 中读取（`sync/elasticsearch.rs`，`Source::Elasticsearch`），不再以
  “尚不支持”拒绝。
- **完成标准**：fit 的 `sync/elasticsearch` 源测试移植后对着替身集群通过（两种发行版上快照完整且有序；轮询读到快照
  期间的变化，包括跨页的同一值上的多个；超过位置所存 `_id` 数的同值文档各读一次；从每个位置重启没有缺口；时间点
  或 scroll 失效；分片失败、拒绝、集群繁忙、故障转移、连接断开；页大小随字节数和客户端上限调整；`deleted_field`；
  游标的范围和映射；作业的切片通过流水线，每个文档一次），fit 的互操作测试（`test/sync/source_test.go`）移植并
  `#[ignore]`，在 `AKIT_SYNC_ES_URL` 和 `AKIT_SYNC_OS_URL` 指定的集群上运行（`AKIT_SYNC_SOURCE_DOCS` 个文档，
  默认 100,000）。
- **涉及**：`akit-sync-elasticsearch`（`source.rs`、`conn.rs`）、`akit-config`（`sync/elasticsearch.rs`、
  `sync.rs`）、`tests/compat`、`docs/reference`。
- **fit**：`sync/elasticsearch/source.go` 及其测试（`source_test.go`、`edges_test.go`、`client_test.go`）、
  `test/sync/source_test.go`；I169。
- **状态**：done（2026-11-30）；见进展日志。

### I177 同步 VIII：ClickHouse 作为目标和源

- **做什么**：在新 crate `akit-sync-clickhouse` 中实现 fit 的 I170，通过 akio 的异步客户端走 ClickHouse 的 HTTP 接口，
  与 I175 相同（角色的 engine，或在第一次请求时建立的连接自己的 engine；写入者或读取者的线程等待应答，`Ctx` 结束时放弃；
  每个请求受 `timeout` 限制，60 s，连接最多 10 s，应答最多 64 MiB，不跟随重定向）。`Conn`：从上次应答的那个开始依次使用
  `urls`（连接错误、超时、502、503、504 时故障转移），`password_env` 的基本认证，`ca_file`、`cert_file`、`key_file` 和
  `server_name` 的 TLS，`database`，每次查询都发送的 `settings`，从 `X-ClickHouse-Exception-Code` 读取 ClickHouse 的错误码。
  目标 `clickhouse`：一批中同一张表（`table` 模板，`{namespace}`）的每段连续记录是一次 `INSERT ... FORMAT JSONEachRow`，
  行写成普通 JSON，带 `date_time_input_format=best_effort` 和 `insert_deduplication_token`（`fit-` 加上表、首末位置和条数的
  SHA-256 的 40 个十六进制数字，与 fit 字节相同），每段受 `max_request_bytes`（8 MiB）限制；插入、更新和消息是带 `_version`
  （提交时间的 Unix 纳秒，没有时为 0，或 `version_field` 的值）和 `_deleted` 0 的行，删除是原来的行（或键）带 `_deleted` 1，
  供用 `FINAL` 读取的 `ReplacingMergeTree(_version, _deleted)`；`deletes: "delete"` 写成用 `=` 字面量的轻量 `DELETE`
  （最多 128 KiB），此时插入以 `insert_deduplicate=0` 发送；`ignore`；`plain` 的行不带这两列；DDL 确认而不写入。指出某行
  （`(at row N)`）的数据错误使该记录永久失败，它之前的行单独重写；不指出行的数据错误使该段第一条记录永久失败；其他错误由流水线
  重试。支持并行写入（I174）。源 `clickhouse`：按键集读取表或查询，`WHERE (cursor, key) > ({a0:T}, ...) ORDER BY cursor, key
  LIMIT page_rows`（10,000），边界是列自身类型的查询参数和 `toString` 的文本；然后有 `cursor` 时每 `poll_interval`（5 s）轮询；
  `snapshot: "never"` 从最大的游标之后开始；行是插入，或按 `deleted_column` 是删除；`DateTime` 游标是提交时间；值按列的类型转换
  （`to_value`）。检查点与 fit 字节相同（`{"after":[{"t":...,"v":...}]}`）。在带 `chunk_rows` 的作业中是 `Chunker`（I174）：
  `count()`，然后用 `LIMIT 1 OFFSET chunk_rows` 找每个分块的起点，按键分页读取。参数在 akit-config（`sync/clickhouse.rs`、
  `Source::ClickHouse`、`SinkModule::ClickHouse`）中读取，不再以“尚不支持”拒绝。
- **完成标准**：fit 的 `sync/clickhouse` 测试针对替身服务器移植通过（令牌、字面量和条件、按类型的值、行的解析、参数的拒绝、插入及其
  分段、标记删除和轻量删除、构造错误、版本、拆分和坏行、故障转移、连接测试、源的分页、位置、轮询、`snapshot: "never"`、分块、
  错误），TLS 选项针对 akio 的 TLS 服务器，fit 的互操作测试（`test/sync/clickhouse_test.go`）移植并 `#[ignore]`，针对
  `AKIT_SYNC_CH_URL` 指定的服务器，在基准主机上对 ClickHouse 25.8 以 epoll 和 io_uring 通过。
- **涉及**：`akit-sync-clickhouse`（新）、`akit-config`（`sync/clickhouse.rs`、`sync.rs`）、`akit`（`sync_registry`）、
  `tests/compat`、`docs/reference`。
- **fit**：`sync/clickhouse`（`conn.go`、`sink.go`、`source.go`、`values.go` 及其测试）、`test/sync/clickhouse_test.go`、
  `test/sync/run.sh`；I170。
- **状态**：done（2026-11-30）；见进展日志。

### I178 同步 IX：HTTP 作为源和目标

- **做什么**：fit 的 I171，放在新 crate `akit-sync-http` 中，按 I173 的做法。源 `http`：路由的处理器 `sync_ingest`
  交给它的请求体（`Intake::offer`，从不等待），在流水线的源线程上读成记录：没有 `codec` 时，是一串 JSON 值，每个是
  一个对象或对象数组（因此 JSON 和 NDJSON 都行），按 `json` 编解码器的 `form`（`plain` 行或完整的 `record`）读取，
  `Content-Type` 为 JSON、NDJSON、JSON lines、`+json` 类型、`text/plain` 或没有，其他的拒绝（415）；有 `codec`
  时，任何类型，`framing` 为 `lines`（每一行，跳过空行，去掉 `\r`）或 `body`。请求体在发出任何记录之前整体读完：
  一个坏值以 400 应答，什么都不写入。一个请求是一个事务（多于一条记录时 `Tx.ID` 为 `http-<run>-<n>`），其最后一条
  记录带有位置 `{"run":"<12 个十六进制数字>","request":<n>}`，与 fit 字节相同，因此水位线从不停在请求中间；记录没有
  时补上 `source` `http`、`namespace`（`http`）和请求到达的时间作为提交时间。每个目标都确认了请求的记录后（在水位线
  上，`Source::acknowledged`），请求以 200 和条数应答，`on_error` 处理掉的算作已确认；运行重启时，上次运行发出且
  未被确认的以 503 应答，源被释放（fit 的 `Cleanup`）或其运行停止时，仍在等待的也以 503 应答。
  `max_pending_requests`（1,024，最多 1,000,000）计算从提交到最终应答的请求，`max_pending_bytes`（64 MiB）计算
  尚未读取的请求体，没有在等待的请求体时总能放下一个；超过任一个时请求体立即被拒绝（503）。源按其流水线的名字找到：
  每个流水线名有一个槽，处理器在路由编译时取得它，源在运行期间填入它，同名的第二次运行接管它。目标 `http`：批以
  NDJSON（`application/x-ndjson`）或 JSON 数组（`format: "json"`）发送（`method` 为 `POST` 或 `PUT`），`form`
  为 `plain` 或 `record`，或用 `content_type` 发送 `codec` 的请求体；请求按顺序，每个最多 `max_request_bytes`
  （8 MiB），单独超过的记录永久失败；`headers`（不能是 `Authorization`、`Content-Type`、`Content-Length`、`Host`
  或幂等头），来自环境变量的基本认证（`username`、`password_env`）或 bearer（`bearer_token_env`）；`ca_file`、
  `cert_file`、`key_file`、`server_name` 的 TLS；`idempotency_header`（`Idempotency-Key`）中的幂等键：对每条记录的
  origin（或位置）（先写长度）和请求体的 SHA-256 的 32 个十六进制数字，与 fit 字节相同，请求每次重发都相同。2xx
  确认请求的记录；5xx、408、429、超时或连接错误由流水线从失败的请求开始重试；其他应答（包括 3xx：不跟随重定向）使
  它们永久失败。经 akio 的异步客户端，在角色的 engine（或目标自己的）上，写入者的线程以 `timeout`（30 s）等待，连接
  最多 10 s，应答最多读 1 MiB，错误中带其前 300 字节；`test` 发送 `HEAD`。支持并行写入（I174）。处理器
  `sync_ingest`：`pipeline`、`timeout`（30 s）、`max_body_bytes`（8 MiB，最多 1 GiB）、`retry_after`（1 s，按整秒，
  至少 1）。它在 I/O 线程上随到随读请求体（流式请求体，超过上限时用 akio 的 `limit_body`），放进以 `max_body_bytes`
  为界的缓冲区（超过时 413，声明的长度超过时立即 413），交给源，再把请求置于一个期限之下分离出去（akio 的
  `Detached::deadline`，ADR-195）：由源从流水线的线程应答，或 `timeout` 过后由 akio-http 的定时器以 503 应答。应答为
  JSON，200 时为 `{"records":n}`，否则为 `{"records":0,"error":"..."}`，带 `Cache-Control: no-store`；流水线未运行
  或源已满时 503 并带 `Retry-After`；405 带 `Allow: POST`。参数在 akit-config 中读取（`sync/http.rs`：
  `Source::Http`、`SinkModule::Http`、`Handler::SyncIngest`），不再以“尚不支持”拒绝；处理器在 akit 的 `STANDARD`
  （以及 `akit build` 的）中，连接器在 `akit::sync_registry` 中。
- **完成标准**：fit 的 `sync/httpsync` 测试（`source_test.go`、`sink_test.go`、`edges_test.go`）和
  `handler/syncingest` 测试移植后通过：只在目标拿到记录后才以 200 应答，JSON、NDJSON 和数组都如此，带事务和位置；
  坏请求体 400，其他类型 415；按行和按整体的编解码器；`record` 形式；待处理请求和字节的上限；流水线停止和再次运行时
  以 503 应答；源被接管；被跳过的记录以 200 应答；目标在 503 和超时后的重试带同一个键和同一个请求体；拆成各有自己
  键的 JSON 数组，失败时指出其第一条记录；永久和暂时的应答；键的字节对照 fit 的 `IdempotencyKey`；基本认证和编解码器；
  参数和文件的拒绝；被 `Ctx` 停止的写入；针对要求客户端证书的 akio 服务器的 TLS；作业的并行写入者；`test` 的
  `HEAD`。在测试进程中于 `basic_auth` 之后提供服务：每条记录都重发直到得到 200 的客户端，在服务和同步重启前后不丢失
  任何记录；队列满时立即以 503 和 `Retry-After` 应答，同时其他路由照常服务；401、405、413、400、415，超时后的 503
  和没有流水线运行时的 503；超过上限的分块请求体、被截断的请求体，以及请求体到达期间流水线停止。fit 的 I171 没有
  互操作测试。
- **涉及**：`akit-sync-http`（新）、`akit-config`（`sync/http.rs`、`sync.rs`、`model.rs`）、`akit`
  （`sync_registry`、`STANDARD`、`build` 的 `STANDARD`、workers 的用例）、`tests/compat`、`docs/reference`、
  `docs/modules.md`。
- **fit**：`sync/httpsync`（`source.go`、`sink.go` 及其测试）、`handler/syncingest`（`syncingest.go` 及其测试）；I171。
- **状态**：done（2026-11-30）；见进展日志。

### I194 同步：S3 及兼容存储作为源和目标

- **做什么**：在新 crate `akit-sync-s3` 中实现 fit 的 I187，与 I177 一样通过 akio 的异步 HTTP 客户端（照搬 `conn.rs` 的模式：
  角色的 engine，或在第一次请求时建立的连接自己的 engine；写入者或读取者的线程等待应答，`Ctx` 结束时放弃；每个请求受
  `timeout` 限制，60 s，连接最多 10 s，应答最多 80 MiB，不跟随重定向；超过 1 MiB 的请求体按连接的排空以 256 KiB 的片写入，
  排队不超过 1 MiB）。AWS 签名第 4 版是 akit 自己的（`Signer`，fit 的决定：fit 和 fib 里都没有能说 S3 的东西），基于
  akio-crypto 的 SHA-256 和 HMAC：签整个请求体的 SHA-256（不用 `UNSIGNED-PAYLOAD`），签 `host`、`content-type`、
  `content-md5` 和 `x-amz-*`，当天的签名密钥缓存。`Conn`：`endpoint`（省略时为 `region` 的 AWS 端点），`addressing` 对 AWS
  为 `virtual`、对端点为 `path`（含点的桶在 HTTPS 上用 `virtual` 时拒绝），`access_key_id` 及其由 `secret_access_key_env`
  给出的密钥和 `session_token_env`，在模块加载时读取一次（不读 AWS 凭证链），没有它们时请求不签名，`ca_file` 和
  `server_name` 的 TLS；S3 的错误从其 XML（`Code`、`Message`）中读取，用本 crate 自己的小 XML 读取器。目标 `s3`：每批按编解码器
  （`line`、`json`、`csv`、插件的；`{ext}` 为 `.txt`、`.jsonl`、`.csv`，`gzip` 时加 `.gz`，`Content-Type` 相应）写成若干个
  由行组成的对象，超过 `max_object_bytes`（64 MiB，最多 5 GiB）或键中有命名空间而命名空间改变时开始新对象，每个对象整体写入；
  不跨批保留任何东西，所以对象按目标的 `batch` 限制滚动。对象由 `key`（`{namespace}/{date}/{timestamp}-{position}{ext}`）按其
  第一条记录命名：它的 UTC 提交时间（没有时取时钟的）和 `{position}`，即其命名空间和来源、或位置、或最近的位置及距离、或其行的
  SHA-256 的 20 个十六进制数字，与 fit 字节相同；所以重写的一批是同样的对象和同样的字节。第一个对象之后的失败是该批从该对象第一条
  记录起的失败；编解码器失败的记录或超过 1024 字节的键永久失败。支持并行写入（I174）。源 `s3`：在 `prefix` 下从上一个键（最初为
  `start_after`）起 `ListObjectsV2`，每页 1,000，以 `/` 结尾的键跳过，忽略 `start-after` 的服务器也能处理；每个对象按
  `range_bytes`（8 MiB，最多 64 MiB）分段读取，带 `If-Match` 其 `ETag`（改变了：运行失败；不见了：带警告跳过；416：到末尾；
  整体回 200 的服务器：从偏移读），按 `decompress` 解 gzip（`auto` 按 `.gz`，多个 gzip 成员依次读，与 Go 相同），行与 `file`
  源相同（去掉 `\r`，读取没有换行的最后一行，`max_line_bytes` 截断并计数，编解码器失败的行成为带该行和错误的消息记录）；记录的
  命名空间是键（或 `namespace`），键为 `{object, offset}`（和 `n`），提交时间为对象的最后修改时间；每行最后一条记录的位置是该行之后的
  `{"key":...,"offset":...}`，对象的最后一条带 `"end":true`，与 fit 字节相同，所以重启在对象内部继续（gzip 的对象从头再读，跳过偏移
  之前的字节）；流模式每 `poll_interval`（30 s，基于 `Clock`）重新列举。参数在 akit-config（`sync/s3.rs`、`Source::S3`、
  `SinkModule::S3`）中读取，不再以“尚不支持”拒绝。
- **完成标准**：fit 的 `sync/s3` 测试针对检查每个请求签名的替身桶移植通过（SigV4 对 AWS 公布的四个示例、转义、参数的拒绝、URL、
  写两次的一批、部分写入、命名空间和令牌、键和 CSV、时钟、错误、在普通和 gzip 对象内部继续、轮询、对象变化、列举、gzip、记录、
  连接测试、往返），TLS 和会话令牌针对 akio 的 TLS 服务器，fit 的互操作测试（`test/sync/s3_test.go`）移植并 `#[ignore]`，针对
  `AKIT_SYNC_MINIO_URL` 和 `AKIT_SYNC_SEAWEED_URL` 指定的服务器，在基准主机上对 MinIO 和 SeaweedFS 以 epoll 和 io_uring 通过。
- **涉及**：`akit-sync-s3`（新）、`akit-config`（`sync/s3.rs`、`sync.rs`）、`akit`（`sync_registry`）、`tests/compat`、
  `docs/reference`。
- **fit**：`sync/s3`（`sigv4.go`、`client.go`、`sink.go`、`source.go` 及其测试）、`test/sync/s3_test.go`、`test/sync/run.sh`；
  I187。
- **状态**：done（2026-11-30）；见进展日志。

### 数据库协议的网络（I188 至 I190b、I206 至 I208）

MongoDB 和 SQL Server 的源与目标像消息系统那样（见下）通过 `akit-sync-net` 连接服务器：由角色的 akio
engine 拨出的连接，由连接器的线程在期限内读写，`Ctx` 结束时中断等待。TLS 也在该线程上运行，基于连接之上的
akio `BlockingTls`（akit 的 A328，akio 的 ADR-201）：MongoDB 从一开始就是 TLS，SQL Server 在其 pre-login 包内
（TDS 7.4）或最先（TDS 8）。每种协议都按 fit 的实现用 Rust 写在各自的 crate 里（没有驱动、没有异步运行时，规则
16）；互通测试在基准主机的 Docker 中运行，单元测试像 fit 一样针对进程内的假服务器。

### I188 同步：MongoDB 客户端，BSON 与 OP_MSG

- **做**：fit 的 I181，放在 `akit-sync-mongo` 的 `wire` 中：BSON 与记录值互转（无对应的类型标记为规范扩展
  JSON，该形状的 map 写回为其类型；整数为 int64，小数精确地为 decimal128 否则拒绝，时间为 UTC 毫秒），带段的
  `OP_MSG` 并读取校验和，经 `OP_MSG` 的 `hello`，按 fit 的方式寻找主节点（种子，然后服务器给出的成员，在选择超时内
  按 100 毫秒到 1 秒的轮次；没有监视线程：连接出错或收到非主节点应答时重新寻找），命令最多发送两次，到主节点的
  有界连接池（`max_conns`，4），游标占用其连接，`getMore`，不带 SASLprep 的 SCRAM-SHA-256（每个客户端保存加盐
  密码），TLS，拒绝 4.2 以前的服务器，每次往返都有超时，读取应答前检查其大小，带 fit 选项的 `mongodb://` 连接串
  （其他选项拒绝）。
- **完成标准**：fit 的 `sync/mongo/wire` 测试移植后通过，针对进程内假服务器（另有 BSON 模糊测试目标）；在基准主机
  的 Docker 中与 MongoDB 6、7、8 的副本集互通，经 TLS 和 SCRAM，主节点降级后能跟上新主节点。
- **涉及**：`akit-sync-mongo`（新）。
- **fit**：`sync/mongo/wire`；I181。
- **状态**：已完成（2026-11-30）；见进展日志。

### I189 同步：MongoDB 作为源

- **做**：fit 的 I182：源 `mongo`，集合、数据库（对 `ns.coll` 的 `$match`）或整个部署的变更流，`fullDocument` 为
  `updateLookup` 或 `whenAvailable`；键为 `{"_id": ...}`；位置采用记录的规范 JSON（`{"token": ...}`，快照期间为流的
  起始令牌、命名空间和最后的 `_id`）；先取得流的起始令牌，再按 `_id` 用 `find` 在 `_id` 索引上的 `min` 和 `max`
  读快照，读关注为 `majority`；由 `lsid` 和 `txnNumber` 得到事务；`drop`、`rename` 和 `dropDatabase` 为 `ddl` 记录；
  游标原地恢复最多五次；oplog 已丢失的令牌或 invalidate 为错误，要求新的快照；作业的分块来自 `count` 和排序后的
  `$sample`（`chunk_documents`，100,000）。
- **完成标准**：fit 的 `sync/mongo` 源测试移植后针对假服务器通过；互通：快照之后的各类变更和经 TLS 的事务、从某个
  位置重启、drop 与 invalidate、主节点降级、随机终止下的复制最终一致、作业的分块。
- **涉及**：`akit-sync-mongo`、`akit-config`（`sync/mongo.rs`）、`akit`、`tests/compat`、`docs/reference`。
- **fit**：`sync/mongo/source.go`；I182。
- **状态**：已完成（2026-11-30）；见进展日志。

### I190、I190b 同步：MongoDB 作为目标；一套 MongoDB 连接参数

- **做**：fit 的 I183 和 I183b：目标 `mongo`，按 `_id` 替换式 upsert 的 `update` 和 `limit: 1` 的 `delete`，无序，每批
  只发送每个文档的最后一条记录，失败文档的那一段按顺序重写，使错误指明确切的记录；文档的写错误为永久错误，除非其
  代码表明可以通过；写关注（`w`、`journal`、`write_timeout`；拒绝 `w: 0`）；命名空间的数据库与集合，`database` 和
  `collection` 可覆盖；基于客户端连接池的并行目标。源和目标从一开始就共用一套连接参数（fit 的 I183b：`uri` 或
  `hosts`、`replica_set`、`username`、`password_env`、`auth_source`、`tls`、`ca_file`、`cert_file`、`key_file`、
  `server_name`、`connect_timeout`、`timeout`、`max_conns`；`uri` 中不得有密码）。
- **完成标准**：fit 的目标测试移植后通过；互通：随机分批写入、并从更早的记录重写的变更，最终与变更结果一致；
  `generate` 的记录经随机终止的流水线后与不终止的运行相同；包含所有 BSON 类型的集合逐字节复制；验证器的拒绝为
  永久错误；连接测试；MongoDB 到 MongoDB。
- **涉及**：`akit-sync-mongo`、`akit-config`（`sync/mongo.rs`）、`tests/compat`、`docs/reference`。
- **fit**：`sync/mongo/sink.go`、`sync/mongo/conn.go`；I183、I183b。
- **状态**：已完成（2026-11-30）；见进展日志。

### 数据库的线路格式（I179 至 I187）

MySQL 和 PostgreSQL 的客户端在各自的 crate（`akit-sync-mysql`、`akit-sync-postgres`）中用 Rust 写出，与 fit
自己写的一样（`sync/mysql/wire`、`sync/postgres/wire`），基于 `akit-sync-net` 的 `Io`：由角色的 akio 引擎
拨号的连接，流水线的线程在超时之内把它当作阻塞流读写，I/O 线程只填充其有界的收件箱。fit 关于数据库连接是在
自己的 goroutine 上的阻塞连接的决定照样成立：流水线的线程就是那个 goroutine。两者都在明文交换之后开始 TLS，
TLS 是基于流的 akio `BlockingTls`（A328，akio 的 ADR-201，自 `1174dbf2` 起在 akio 的 main 上）。没有 TLS 时，MySQL 的 `caching_sha2_password` 完整认证需要 RSA-OAEP（A329）：
在此之前它在 TLS 上或用服务端已缓存的密码可用，否则失败并写明 A329。互通测试在基准主机上的 Docker 中运行
（fit 的 `test/sync/mysql.sh` 和 `postgres.sh` 的镜像和设置），使用自己的目录，遵守主机的锁规则；单元测试针对
服务器的进程内模拟运行，与 fit 的相同。各节中 fit 待审的决定照原样约束。

### I179 同步 VI b：MySQL 客户端：连接、认证与查询

- **做什么**：fit 的 I172，在 `akit-sync-mysql` 的 `wire` 中：握手；`mysql_native_password`、
  `caching_sha2_password`（快速路径，以及在 TLS 上或用服务端 RSA 公钥的完整认证，A329）、
  `sha256_password`、仅在 TLS 上的 `mysql_clear_password`；认证切换；文本查询和结果集；二进制协议的预处理
  语句；在 65,535 个占位符和 `max_allowed_packet` 之内带参数的多行插入；事务；每次等待都受配置的超时约束；
  值按列定类型，与 fit 相同（决定 6），参数与 fit 相同（决定 7）；一次一个调用；一个包至多 64 MiB，4,096 列；
  不做压缩、`LOAD DATA LOCAL`、多语句和长数据。TLS 基于 akio 的 `BlockingTls`（A328）。
- **完成标准**：fit 的 `sync/mysql/wire` 测试移植后针对进程内模拟服务器通过；在基准主机的 Docker 中用 MySQL
  5.7、8.0、8.4 和 MariaDB 10.11、11：每种列类型经预处理语句往返，每种插件都能认证，服务端在结果中途关闭是
  错误而不是挂起。
- **涉及**：`akit-sync-mysql`（新）、`akit-sync-net`。
- **fit**：`sync/mysql/wire`；I172。
- **状态**：done（2026-11-30）；见进度日志。MySQL 5.7 的官方镜像只以 RSA 和 DHE 密钥交换提供 TLS，akio 的 TLS
  没有它们：akit 以明文连接 5.7。

### I180 同步 VI c：MySQL binlog：事件和值

- **做什么**：fit 的 I173，在 `akit-sync-mysql` 的 `binlog` 中：整事件的解码器，保留格式描述和表映射（格式
  描述、rotate、MySQL 和 MariaDB 的 GTID 以及 8.3 的带标签 GTID、query、带可选元数据的表映射、v1 和 v2 的
  行事件、应用部分 JSON 更新、XID、v1 和 v2 的心跳、MariaDB 的压缩事件和基于 akio 的 zstd 与 deflate 的
  MySQL `Transaction_payload`），校验 CRC32；每种列类型按 fit 的决定 2 转为 akit-sync 的值；binlog 文件读取器；
  fit 的上限（事件 64 MiB，一个行事件的值 64 MiB，4,096 列和表映射，JSON 100 层）。
- **完成标准**：fit 捕获的 binlog（`testdata/*.binlog`，每种服务器版本）解码出工作负载的行；对读取器的 fuzz
  目标既不 panic 也不超出上限分配；每个捕获的事件改变一个字节或截断后都能解码或干净地失败。
- **涉及**：`akit-sync-mysql`。
- **fit**：`sync/mysql/binlog`；I173。
- **状态**：done（2026-11-30）；见进度日志。捕获 fit 测试数据的互通测试是 fit 的；akit 解码同样的捕获文件。

### I181 同步 VI d：MySQL 和 MariaDB 作为源

- **做什么**：fit 的 I174：源 `mysql`（`server_id`、`tables` 和 `exclude` 通配、`keys`、`heartbeat`，以及
  目标的连接参数）：以副本身份连接，检查 `log_bin`、`binlog_format = ROW` 和 `binlog_row_image = FULL`，从
  检查点的 GTID 集合或文件与偏移开始（MySQL 的 `COM_BINLOG_DUMP_GTID`，MariaDB 的 `slave_connect_state`），
  否则从现在开始；列名取自表映射或 `information_schema`，遇 DDL 后重新读取；改变键的更新作为删除加插入；事务的
  记录带标记，最后一条带位置；DDL 作为 `ddl` 记录；中断的流从原处重读；以字节计的延迟。
- **完成标准**：fit 的 `sync/mysql` 源测试移植后针对模拟服务器通过；在 Docker 中：跨表的插入、更新和删除，流
  中途的 DDL，服务端重启和 binlog 清除（报错要求新快照）；在随机点杀死 akit 不丢失事务。
- **涉及**：`akit-sync-mysql`、`akit-config`（`sync/mysql.rs`）、`akit`、`tests/compat`、`docs/reference`。
- **fit**：`sync/mysql/source*.go`；I174。
- **状态**：done（2026-11-30）；见进度日志。在 I182 之前 `snapshot` 只接受 `never`。

### I182 同步 VI e：MySQL 快照及其向 binlog 的交接

- **做什么**：fit 的 I175：`snapshot` 为 `initial`、`always` 或 `never`：先读 binlog 位置，然后在带一致性
  快照的 `REPEATABLE READ` 事务中按主键分块读取每张表，不加全局锁；之后流从先读到的位置开始；进度在检查点中；
  没有键的表被拒绝，除非 `keys` 指定一个；快照作为 `mode: "once"` 作业（I174）的 `Chunker`。
- **完成标准**：fit 的快照测试移植后通过；在 Docker 中，快照期间有写入的表在快照结束后目标与源的校验和相等，
  中断的快照从下一块继续。
- **涉及**：`akit-sync-mysql`。
- **fit**：`sync/mysql/source_snapshot.go`；I175。
- **状态**：done（2026-11-30）；见进度日志。经目标按校验和检查随 I183 的目标提供；在此之前互通测试逐行比较副本。

### I183 同步 VI f：MySQL 和 TiDB 作为目标

- **做什么**：fit 的 I176：目标 `mysql`：插入和更新作为 `INSERT ... ON DUPLICATE KEY UPDATE`，按键删除，按表
  批量成多行语句；`transactions` 为 `source` 或 `batch`；`ddl` 为 `report` 或 `stop`；像 fit 的 `sync/tidb`
  一样处理或拒绝 TiDB 的差异（事务大小、`AUTO_RANDOM`）；作业的并行写入。
- **完成标准**：fit 的目标测试移植后通过；在 Docker 中，混合负载下 MySQL 到 MySQL 的流水线在重放和杀死之后
  按校验和相等，对 TiDB 亦然。
- **涉及**：`akit-sync-mysql`、`akit-config`、`tests/compat`、`docs/reference`。
- **fit**：`sync/mysql/sink.go`、`sync/tidb`；I176。
- **状态**：done（2026-11-30）；见进度日志。fit 的 `sync/tidb` 是 TiDB 源，随 I192 的 TiCDC 提供；`checkpoint: sink`
  自 I198 起生效。

### I184 同步 VI g：PostgreSQL 客户端

- **做什么**：fit 的 I177，在 `akit-sync-postgres` 的 `wire` 中：启动；TLS（`sslmode`，使用 TLS 时默认
  `verify-full`；akio 的 `BlockingTls`，A328）；带与不带通道绑定的 SCRAM-SHA-256，MD5 除非启用否则拒绝；简单和扩展查询协议；
  `COPY FROM STDIN`；复制连接的命令；PostgreSQL 13 至 17。
- **完成标准**：fit 的 `sync/postgres/wire` 测试移植后针对模拟服务器通过；在 Docker 中对每个版本：每种常见类型
  经扩展协议往返，`COPY` 一百万行，带与不带通道绑定的 SCRAM。
- **涉及**：`akit-sync-postgres`（新）、`akit-sync-net`。
- **fit**：`sync/postgres/wire`；I177。
- **状态**：done（2026-11-30）；见进度日志。

### I185 同步 VI h：PostgreSQL 作为源

- **做什么**：fit 的 I178：源 `postgres`：缺少时创建发布和槽（`create`）或要求它们存在；用 `pgoutput`
  `START_REPLICATION`（协议 2，服务端支持时流式传输大事务）；relation、insert、update、delete、truncate、
  begin 和 commit 消息转为按类型 OID 定类型的记录；检查 `REPLICA IDENTITY`；只在目标确认后才以已刷新 LSN 发送
  standby 状态；应答 keepalive；带警告阈值的槽延迟。
- **完成标准**：fit 的源测试移植后通过；在 Docker 中对每个版本：跨表变更、大事务、truncate、服务端重启；
  `confirmed_flush_lsn` 永不超过目标已有的；杀死进程不丢失事务。
- **涉及**：`akit-sync-postgres`、`akit-config`（`sync/postgres.rs`）、`akit`、`tests/compat`、`docs/reference`。
- **fit**：`sync/postgres/source*.go`；I178。
- **状态**：done（2026-11-30）；见进度日志。在 I186 之前 `snapshot` 只接受了 `never`。

### I186 同步 VI i：PostgreSQL 快照

- **做什么**：fit 的 I179：用 `EXPORT_SNAPSHOT` 创建槽，在 `SET TRANSACTION SNAPSHOT` 到它的事务中按键并行
  分块读取表；流从槽的一致点开始；进度在检查点中；作为作业的 `Chunker`。
- **完成标准**：fit 的快照测试移植后通过；在 Docker 中，写入期间的快照按校验和相等；导出的快照已不存在的续读
  快照从头读取该表并说明。
- **涉及**：`akit-sync-postgres`。
- **fit**：`sync/postgres/source_snapshot.go`；I179。
- **状态**：done（2026-11-30）；见进度日志。

### I187 同步 VI j：PostgreSQL 作为目标

- **做什么**：fit 的 I180：目标 `postgres`：`INSERT ... ON CONFLICT (key) DO UPDATE` 和按键删除，按表批量；
  快照时 `COPY` 到临时表再合并；需要时保留源的事务；类型从记录的值映射，映射写入文档。
- **完成标准**：fit 的 `sync/postgres/sink` 测试移植后通过；在 Docker 中，混合负载下 PostgreSQL 到 PostgreSQL
  和 MySQL 到 PostgreSQL 的流水线在重放和杀死之后按校验和相等。
- **涉及**：`akit-sync-postgres`、`akit-config`、`tests/compat`、`docs/reference`。
- **fit**：`sync/postgres/sink`；I180。
- **状态**：done（2026-11-30）；见进度日志。`checkpoint: sink` 自 I198 起生效。

### 消息系统的网络（I191 至 I205）

消息系统的源和目标通过 akit 的一层客户端 `akit-sync-net` 连接服务器，它为这些连接器先写出，由它们的 crate 共用：
由角色的 akio 引擎（`Registry::engine`；测试中用 crate 自己的引擎）拨号的 TCP 或 TLS 连接，带 happy eyeballs
和连接超时；连接的 I/O 线程只把收到的数据追加到连接的收件箱（有界），超过水位时暂停读取，直到连接器的线程取走
其中的数据（规则 8）；连接器的线程（流水线的线程，从不是 I/O 线程）写出请求并在截止时间内从收件箱解析应答，
`Ctx` 结束时等待被打断。akit-tls 的 Redis 客户端（I62）就是这样工作的，这里把它做成通用的。每种协议的线路格式
都在各自的 crate 中用 Rust 写出，与 fit 自己写的一样（没有驱动，没有异步运行时，规则 16）。互通测试在基准主机上
的 Docker 中运行，使用自己的目录，遵守主机的锁规则；单元测试针对每种服务器的进程内模拟运行，与 fit 的相同。

`akit-sync-net` 自 2026-11-30 起在 main 上，由数据库线路格式的会话（I179）先行写出：数据库的连接器（MySQL、
PostgreSQL、MongoDB、SQL Server）也共用它；协议自己读取分帧，或在明文交换之后于同一连接上开始 TLS 时
（akio 的 `BlockingTls`，A328），把流当作 `std::io::Read` 和 `Write` 使用（`Stream::into_io`）。

### I191 同步 VI：Kafka 客户端

- **做什么**：fit 的 I184，在 `akit-sync-kafka` 的 `wire` 中：fit 使用的非弹性 API 版本（Produce 3–8、
  Fetch 4–11、ListOffsets 1–5、Metadata 1–8、CreateTopics 2–4、DeleteTopics 1–3、SaslHandshake 1、
  SaslAuthenticate 1、ApiVersions 0），连接时选双方都支持的最高版本；v2 记录批次，支持 gzip、snappy、lz4 和
  zstd（akio 有的用 akio 的编解码器，没有的提 akio API 需求）；SASL PLAIN 和 SCRAM-SHA-256/512、TLS；按 fit 的
  退避重试以跟随 leader；Java 客户端的 murmur2 分区器；每个 broker 一条连接用于生产、元数据和偏移量，一条用于
  拉取；应答有界（`max_response_bytes`），解压在分配内存前就有界。不是消费者组：偏移量保存在检查点中。
- **完成标准**：fit 的 `sync/kafka/wire` 测试移植后针对进程内模拟集群通过；在基准主机的 Docker 中与 Kafka 3.9
  （三个 KRaft broker）和 Redpanda 互通：每种压缩双向可用，SASL 和 TLS，拉取和生产途中停掉 leader 不丢数据。
- **涉及**：`akit-sync-kafka`（新）、`akit-sync-net`（新）。
- **fit**：`sync/kafka/wire`；I184。
- **状态**：已完成（2026-11-30）。

### I192 同步 VII：Kafka 作为源和目标

- **做什么**：fit 的 I185：源 `kafka`（从检查点的偏移量读取主题和分区，`{"offsets": {topic: {partition: next}}}`
  放在每条消息的最后一条记录上，一条消息的记录是一个事务；`start`、`offset_reset`，默认只读已提交消息，每分钟
  发现新增分区；作业在每个分区开始时的末尾停止），目标 `kafka`（记录的键作为消息键，murmur2 的分区，一批中
  无键的记录写到同一分区，`max_batch_bytes` 的批次，`acks: "all"`，`compression: "lz4"`，带键的删除写成墓碑，
  `MESSAGE_TOO_LARGE` 先拆分再永久失败），以及编解码器 `raw`。其余编解码器和源 `tidb` 属于 I192b。
- **完成标准**：fit 的 `sync/kafka` 测试移植后针对模拟集群通过；在基准主机上互通：带键消息的 Kafka 到 Kafka
  复制在多次杀进程后保持每个键的顺序且不丢数据，在 Kafka 和 Redpanda 上。
- **涉及**：`akit-sync-kafka`、`akit-config`（`sync/kafka.rs`）、`akit`、`tests/compat`、`docs/reference`。
- **fit**：`sync/kafka`；I185。
- **状态**：已完成（2026-11-30）。

### I192b 同步 VII b：Kafka 的变更事件编解码器；经 TiCDC 的 TiDB

- **做什么**：fit 的 I185 的其余部分：编解码器 `canal_json`、`debezium` 和 `ticdc_simple`，与 fit 的逐字节相同，
  可用于任何接受编解码器的源和目标；MySQL 客户端（I179）进入 main 后再加源 `tidb`（TiCDC 到 Kafka 的
  changefeed，以及按某个 TS 经 MySQL 协议读取的快照）。
- **完成标准**：fit 的编解码器测试和 TiCDC 测试数据解码结果与 fit 的相同；在基准主机上互通：记录经 kafka 目标
  写出再经 kafka 源读回，每种编解码器各一遍；TiDB 的 changefeed 在其快照之后被跟随。
- **涉及**：`akit-sync`（编解码器）、`akit-sync-kafka`、`akit-config`、`tests/compat`、`docs/reference`。
- **fit**：`sync/kafka`（编解码器）、`sync/tidb`；I185。
- **状态**：done（2026-11-30）；见进度日志。

### I193 同步 VIII：Redis 作为源和目标

- **做什么**：fit 的 I186：`akit-sync-redis` 中的 RESP2 和 RESP3 客户端（`HELLO 3 AUTH ... SETNAME`，不支持时
  退回 RESP2 和 `AUTH`，`SELECT`，TLS，流水线，RESP3 的每种类型，跳过属性，丢弃推送，应答有界：字符串 64 MiB，
  每个应答 1<<20 个元素和 256 MiB，最多 8 层），源和目标各一条连接，首次使用时拨号，断开后重新拨号。源 `redis`
  用 `XREAD` 从检查点的 ID 之后读取流（每条记录带 `{"streams": {...}}`），`snapshot` 为 `initial` 或 `never`，
  `form` 为 `fields` 或 `record`；目标 `redis` 用 `XADD` 写到由命名空间决定的流（`entry_id` 为 `auto` 或 `key`，
  不大于流顶部的 ID 视为已写入），或每条记录一个键（`json` 或 `record` 的 `SET`，`hash` 为
  `MULTI`/`DEL`/`HSET`/`PEXPIRE`/`EXEC`，删除时 `DEL`，`ttl`），流水线最多 `max_pipeline` 条；重试的服务器错误
  列表与默认值同 fit。
- **完成标准**：fit 的 `sync/redis` 和 `sync/redis/wire` 测试移植后针对进程内模拟通过；在基准主机的 Docker 中与
  Redis 7 和 Valkey 8 互通：使用 `entry_id: "key"` 时，经多次杀进程复制的流中每个条目恰好一次。
- **涉及**：`akit-sync-redis`（新）、`akit-sync-net`、`akit-config`（`sync/redis.rs`）、`akit`、`tests/compat`、
  `docs/reference`。
- **fit**：`sync/redis`；I186。
- **状态**：已完成（2026-11-30）；见进展日志。

### I196 同步 XI：指标、日志和死信

- **做什么**：在 `akit-sync` 中实现 fit 的 I189：目标 `dead_letters`（流水线的死信保存在 `state_dir` 中一个有界的
  JSONL 文件里，与 fit 逐字节相同，`max_records`、`max_bytes`、`when_full`），经 `Runtime` 列出、删除和重放
  （`dead_letters`、`drop_dead_letters`、`replay_dead_letters`）；每个流水线和目标的指标（进出的记录和字节、批次、
  重试、错误、死信、队列、延迟），经角色的 `metrics` 以 `akit_sync_*` 输出；状态的 `sinks` 和 `dead_letters`；
  每个流水线的错误日志每 10 秒至多一条。Admin API 的死信路由和 `akit sync dead-letters`，基于 I195 的实现。
- **完成标准**：fit 的 `metrics_test.go` 和 `deadletters_test.go` 移植后通过：每个指标都经测试，原因修复后重放的死信
  恰好一次到达目标。
- **涉及**：`akit-sync`、`akit-config`、`tests/compat`、`docs/reference`。
- **fit**：`sync/metrics.go`、`sync/deadletters.go`；I189。
- **状态**：已完成（2026-12-01）；见进度日志。分两部分（决定 313）：先是目标 `dead_letters`，然后基于 I195 的计量和重启
  实现计量、指标、日志、重放、路由和 `akit sync dead-letters`。

### I198 同步 XIII：写入事务型目标的恰好一次

- **做什么**：在 `akit-sync` 中实现 fit 的 I191：目标可以自己保存流水线的检查点，与它所覆盖的记录写在同一个事务中
  （`Sink::keeps_checkpoint`、`Sink::read_checkpoint`，即 fit 的 `CheckpointSink`）；每次运行先询问目标，当每个目标
  保存的位置相同且属于文件的 lineage 时从该位置开始；检查点文件的 `lineage`（每个流在首次启动时生成，每个从源的起点
  开始的新作业也生成）和 `wrote`（仅位置记录之前交给目标的最后一个位置）；`Record::lineage`，http 目标的幂等键和
  doris 的 label 都加入它，与 fit 相同。MySQL、PostgreSQL 和 SQL Server 目标的 `checkpoint: sink`（它们已经创建并
  写入自己的表）从此生效。
- **完成标准**：fit 的 `sinkcheckpoint_test.go` 移植后通过（测试用的保存检查点的目标在每个点被杀后，每条记录恰好一次；
  目标领先于文件时采用目标的位置，文件丢失时采用目标的位置，有目标不保存或保存另一个位置时文件生效，读取失败时重试，
  分块作业使用其文件，停止会结束读取）；fit 的 `exactly_once_test.go` 在基准主机的 Docker 中针对 MySQL、PostgreSQL
  和 SQL Server：在 `checkpoint: sink` 下经多次杀进程，计数每次写入的触发器看到的写入次数与行数相同。
- **涉及**：`akit-sync`、`akit-sync-mysql`、`akit-sync-postgres`、`akit-sync-mssql`、`akit-sync-http`、
  `akit-sync-doris`、`docs/reference`。
- **fit**：`sync/sinkcheckpoint.go`、`sync/checkpoint.go`、`test/sync/exactly_once_test.go`；I191。
- **状态**：核心和目标已完成（2026-12-01）；见进度日志。fit 的重置和手动设置位置（会开始新的 lineage）随
  Admin API（I195）提供。
### I199 同步 XIV：互操作和恢复矩阵

- **做什么**：对 akit 的每个源实现 fit 的 I192 矩阵及 I222 的第二轮：每个源对一组固定的目标（PostgreSQL、MySQL、MongoDB、
  Elasticsearch、ClickHouse、Redis），一条同时写入全部目标的流水线在混合负载下于随机崩溃点被杀，之后每个目标都逐行
  等于源（fit 的 `mxModel`）。源：PostgreSQL、MySQL、MongoDB、经 TiCDC 的 TiDB、Kafka 中 Debezium 的事件、RabbitMQ、
  NATS JetStream、Pulsar、MQTT（Mosquitto 和 EMQX）、SQL Server 的 CDC 和 Doris；Pulsar 和 MQTT 在此期间落地，
  已在矩阵中（决策 343），因此 I213 保留第二轮的文档。
- **完成标准**：矩阵在基准机上的 epoll 和 io_uring 下通过，每一格都通过；其配置在每次测试运行中无需服务器即被检查。
- **涉及**：`tests/sync-matrix`、`tests/sync/matrix.sh`、`tests/sync/mysql.sh`、`tests/sync/nats.sh`。
- **fit**：`test/sync/matrix_test.go`、`test/sync/matrix2_test.go`、`test/sync/run.sh`；I192、I222。
- **状态**：已完成（2026-12-01；决策 340-343）；见进度日志和[矩阵](../tests/sync-matrix/README.zh-CN.md#矩阵)。

### I200 同步 XV：基准的测试框架

- **做什么**：fit 的 I193 测试框架，akit 作为其中一个 mover，像 HTTP 基准加入 fit 的那样：在 fit 位于
  `bench/FIT_REV` 的 `bench/sync` 上叠加 akit 的 mover 和配置（`bench/sync`：场景、akit 读取的 fit 配置、fit 的结果和
  评分报告），由 `bench/sync/run.sh` 在基准机上准备并启动；一次运行中两个 akit 构建（`-base`），用于同一次运行中的
  比较。运行属于维护者的基准任务（规则 30）。
- **完成标准**：测试框架能在基准机上准备和构建（`-dry`），叠加了 akit 的 fit `run.sh` 能被解析且保留 fit 的场景，
  akit 的配置能通过校验；计划的运行和报告属于基准任务。
- **涉及**：`bench/sync`、`bench/README.md`、`crates/akit/tests/bench_sync.rs`。
- **fit**：`bench/sync`、`bench/cmd/benchreport`；I193。
- **状态**：测试框架完成（2026-12-01；决策 318-322）；见进度日志。它的运行，即 fit 的计划和 I196 每 sink 计数器的
  开销，是[基准状态](#基准与优化状态)中的行。先于 I199（其矩阵）落地。

### I201 同步 XVI：Sync 的文档和示例

- **做什么**：fit 的 I194：一份 Sync 指南，`docs/guides/sync.md` 及其中文版：概念、每个连接器及一份能加载的配置、
  每个源在其服务器上需要什么、系统间的类型、变换、编解码器和插件、批作业（分块的源、并行写入者）、检查点模式和
  `checkpoint sink`、死信、Admin API、`akit sync` 和控制台、指标、运维；fit 的四个示例。
- **完成标准**：指南中的每个配置都能通过校验（`tests/docs_examples.rs`），中英文显示相同的配置，链接已检查。
- **涉及**：`docs/guides`、`docs/reference`（`sync` 引言）、`crates/akit/tests/docs_examples.rs`。
- **fit**：`docs/sync.md`；I194。
- **状态**：已完成（2026-12-01；决策 340-343）；见进度日志。

### I195、I195b 同步 IX b：Admin API 和 `akit sync`；连接测试

- **做什么**：fit 的 I188 和 I188b：Admin API（以及经由控制台）中的 `/sync/pipelines`：每条流水线的状态、位置、
  延迟、吞吐、队列、错误数和最后一个错误；暂停、恢复、新的快照；查看、设置和重置检查点（会跳过或重放记录的变更需要
  `confirm`）；测试源或目标的连接；试运行，读取最初的若干记录并经过变换，不写入、不保存位置；对未应用的流水线配置的
  `POST /sync/test` 和 `/sync/dry-run`。在其上提供 `akit sync status|pause|resume|snapshot|checkpoint|test|dry-run`。
  各连接器的连接测试，每个都是不写入记录的轻量检查，fit 中有测试的连接器都有（I195b）。
- **完成标准**：移植后的 fit `sync/control_test.go` 通过；每个端点都经 `akit run` 和 `akit sync` 驱动；试运行不改变检查点
  和目标；暂停挂起源并保留检查点；文件连接器的测试在单元测试中能通过也能失败。
- **涉及**：`akit-sync`（`runtime/control.rs`、`admin.rs`、`Source` 和 `Sink` 的 `connection_test`）、各连接器 crate、
  `akit-admin`（`/node` 的能力 `sync`）、`akit`（`sync_admin.rs`）、`docs/guides/admin-api.md`。
- **fit**：`sync/control.go`、`admin/sync.go`、`cli/syncadmin.go`、各连接器的 `Test`；I188、I188b。
- **状态**：已完成（2026-12-01）；见进展日志。

### I197 同步 IX c：控制台的同步页面

- **做什么**：fit 的 I190：控制台的**同步**菜单（带状态、延迟和吞吐迷你图的流水线列表；一条流水线的概览、由 schema 生成的编辑器、
  测试连接、试运行、检查点和死信，每个会跳过或重放记录的变更都需确认），基于 I195 的 Admin API；助手的四个只读工具
  `sync_pipelines`、`sync_test`、`sync_dry_run` 和 `sync_dead_letters`，除非设置 `admin.assistant.data.send_records`，记录的值
  只显示其类型；技能 `sync-pipeline`。
- **完成标准**：移植后的 fit `sync_test.go`（助手的）和 `TestSyncWords`（页面的）通过；页面调用 I195 提供的端点。
- **涉及**：`akit-assistant`（`sync.rs`）、`akit-admin`（`tests/sync_pages.rs`）、`docs/guides/console.md`。
- **fit**：`app/workbench/web/sync`、`assistant/tools_sync.go`、`assistant/skills/sync-pipeline.md`；I190。
- **状态**：已完成（2026-12-01）；见进展日志。页面和技能随控制台到来（I91，按决定 037 改名）；其死信在 I196 合入后可用。

### I202 同步 XVII：RabbitMQ 作为源和目标

- **做什么**：fit 的 I211：`akit-sync-rabbitmq` 中的 AMQP 0-9-1 客户端（协商、PLAIN 和 EXTERNAL、TLS、心跳、
  `connection.blocked`、`channel.flow`、`basic.qos`、消费、ack 和 nack、发布确认、`basic.return`，帧受
  `frame_max` 限制，消息体受 `max_message_bytes` 限制）；源 `rabbitmq`（带预取地消费队列，每条投递在每个目标都
  拿到后才确认，位置由 broker 保存，stream 队列的偏移量在检查点中），目标 `rabbitmq`（用路由键模板发布到交换机，
  持久化，一批在确认后才算写入，消息 ID 来自记录的位置）。
- **完成标准**：fit 的 `sync/rabbitmq` 测试移植后针对进程内 broker 通过；在基准主机的 Docker 中与 RabbitMQ 3.13
  和 4.1 互通：经多次杀进程消费完的 quorum 队列不丢数据，stream 队列从其偏移量继续，TLS 上的确认使一批等到
  broker 拿到。
- **涉及**：`akit-sync-rabbitmq`（新）、`akit-config`（`sync/rabbitmq.rs`）、`akit`、`tests/compat`、
  `docs/reference`。
- **fit**：`sync/rabbitmq`；I211。
- **状态**：已完成（2026-11-30）。

### I203 同步 XVIII：NATS JetStream 作为源和目标

- **做什么**：fit 的 I212：`akit-sync-nats` 中的 NATS 客户端（文本协议、TLS、token、用户名和密码、用 Ed25519
  签名的 NKey 和 JWT 凭据、在服务器和 INFO 的 `connect_urls` 之间重连、lame duck 模式、保活；通过其主题访问的
  JetStream API）；源 `nats`（持久的拉取消费者，需要时创建，消息在目标拿到后确认，流序号在记录和检查点中；核心
  主题至多一次）；目标 `nats`（JetStream 发布，`Nats-Msg-Id` 来自记录的位置；可选核心发布）。
- **完成标准**：fit 的 `sync/nats` 测试移植后针对进程内服务器通过；在基准主机上与 nats-server 2.10 和 2.11
  （三个 JetStream 节点）互通：经多次杀进程和一个节点重启复制的流最终相等；发送两次的一批只存一次。
- **涉及**：`akit-sync-nats`（新）、`akit-config`（`sync/nats.rs`）、`akit`、`tests/compat`、`docs/reference`。
- **fit**：`sync/nats`；I212。
- **状态**：done（2026-11-30）；见进度日志。

### I204 同步 XIX：Apache Pulsar 作为源和目标

- **做什么**：fit 的 I213：`akit-sync-pulsar` 中 Pulsar 的二进制协议（protobuf 命令手工编码；带重定向和代理的
  lookup、分区元数据、生产者、reader 和订阅、flow 许可、批次、LZ4、zlib、zstd 和 snappy、TLS 和 token、保活）；
  源 `pulsar`（每个分区一个 reader，从检查点的消息 ID 开始，或在目标拿到后累积确认的持久订阅）；目标 `pulsar`
  （序列 ID 来自记录的位置并开启 broker 去重，用键路由，成批写入）。
- **完成标准**：fit 的 `sync/pulsar` 测试移植后针对进程内 broker 通过；在基准主机上与 Pulsar 3.0 和 4.0
  standalone 互通：经多次杀进程复制的分区主题包含每条消息，每个键的顺序不变；开启去重时发送两次的一批只存一次。
- **涉及**：`akit-sync-pulsar`（新）、`akit-config`（`sync/pulsar.rs`）、`akit`、`tests/compat`、`docs/reference`。
- **fit**：`sync/pulsar`；I213。
- **状态**：已完成（2026-11-30，8aed4fa0）；见进展日志。

### I205 同步 XX：MQTT 作为源和目标

- **做什么**：fit 的 I214 及其后续：`akit-sync-mqtt` 中的 MQTT 3.1.1 和 5 客户端（TLS、用户名和密码、保活、
  clean start 或带过期时间的会话、QoS 0/1/2、主题过滤器和 `$share`、版本 5 的双向属性、主题别名、receive
  maximum、包大小和在途消息上限、遗嘱、`UNSUBSCRIBE`、SCRAM-SHA-1/256/512 的增强认证）；源 `mqtt`（持久会话中的
  订阅，QoS 1 和 2 只在目标拿到后确认，主题作为命名空间，已订阅的过滤器在位置中，从 `topics` 中去掉的取消订阅）；
  目标 `mqtt`（按 QoS 发布到主题模板，可保留，在途消息有界）。
- **完成标准**：fit 的 `sync/mqtt` 测试移植后针对进程内 broker 通过；在基准主机上以 3.1.1 和 5 与 Mosquitto 2
  和 EMQX 5 互通：流水线被杀期间发布的 QoS 1 消息在重启后全部到达，QoS 2 每条一次。
- **涉及**：`akit-sync-mqtt`（新）、`akit-config`（`sync/mqtt.rs`）、`akit`、`tests/compat`、`docs/reference`。
- **fit**：`sync/mqtt`；I214。
- **状态**：已完成（2026-11-30，40cd9765）；见进展日志。

### I206 同步：SQL Server 客户端，TDS、认证与查询

- **做**：fit 的 I215，放在 `akit-sync-mssql` 的 `wire` 中：TDS 7.4 的 pre-login 和带 SQL 认证的 LOGIN7；加密
  `on`（TLS 1.2 放在 pre-login 的包内，每包一条记录，校验证书）、`strict`（TDS 8：TLS 在最先，ALPN `tds/8.0`）或
  `off`（不加密；要求加密的服务器被拒绝），从不只加密登录；批处理和带类型参数的 `sp_executesql`（类型按 fit 由记录
  的值得出），带返回状态和输出参数的存储过程，逐行读取的结果集，涵盖所有列类型（fit 的值类型：整数 int64，decimal
  与 money 为精确文本，日期时间为 UTC 或其偏移，`uniqueidentifier`，max 类型的 PLP 流，`sql_variant`，1252 与
  UTF-8 代码页的 varchar），批量加载（`INSERT BULK`，用表自己的列类型和排序规则），通过 SQL 的事务，每个请求的头中
  带上 ENVCHANGE 给出的事务描述符，用 attention 取消（10 秒内读取其应答），每次等待和写入都受 `timeout` 限制；Azure
  的路由 ENVCHANGE 跟随一次。
- **完成标准**：fit 的 `sync/mssql/wire` 测试移植后针对进程内假服务器通过（pre-login 内的 TLS 和 TDS 8 的 TLS，所有
  类型双向，每种 token 被截断，attention 应答迟到或不应答，服务器在结果中途关闭或沉默）；在 Docker 中与 SQL Server
  2019 和 2022（`strict` 用 2025）互通：所有类型往返一致，批量加载，被取消的 `WAITFOR` 在服务器上不留请求，结果中途
  被杀的会话报错而不是挂起。
- **涉及**：`akit-sync-mssql`（新）。
- **fit**：`sync/mssql/wire`；I215。
- **状态**：已完成（2026-11-30）；见进展日志。

### I206b 同步：SQL Server 的 Windows 与 Entra ID 认证

- **做**：fit 的 I215 其余部分：参数 `auth`（`method` 为 `kerberos`、`ntlm` 或 `entra`，各有自己的参数）；SPNEGO 中带
  双向认证的 Kerberos（AS-REQ 用密码加加密时间戳预认证或用 keytab，TGS-REQ，AP-REQ 和 AP-REP；只用 AES 与
  HMAC-SHA1，经 TCP 连 KDC），像 fit 一样在 akit 中实现，基于 akio-crypto；NTLMv2；安全令牌方式的 Entra ID（服务主体的
  密钥或证书断言、托管标识，或来自环境变量或文件的令牌），令牌保留到过期前五分钟，经 akio 的 HTTP 客户端获取。
  akio-crypto 缺少的部分提为 akio API 请求。
- **完成标准**：fit 的 `krb5`、NTLM 和 Entra 测试移植后通过（RFC 3961/3962 的向量、进程内的 KDC 和 acceptor、
  MS-NLMP 的向量、假令牌端点）；像 fit 一样与 MIT KDC 和 SQL Server 2022 互通（检查 AP-REP）。
- **涉及**：`akit-sync-mssql`、`akit-config`（`sync/mssql.rs`）。
- **fit**：`sync/mssql/wire/krb5`、`ntlm.go`、`entra.go`；I215。
- **状态**：已完成（2026-11-30）；见进度日志。

### I207 同步：SQL Server 作为源

- **做**：fit 的 I216：源 `mssql`，按 LSN 轮询 CDC 变更表（`cdc.fn_cdc_get_all_changes_*`）得到变更，每个事务的变更
  放在一起，LSN 存入检查点，跟随表的两个捕获实例，接纳新加入 CDC 的表，DDL 来自 `cdc.ddl_history`；更轻量的变更跟踪
  选项（键，回读行）；按键无锁读取每张表的快照（开启时用快照隔离），在快照前读到的 LSN 处交接；其他代码页的 varchar
  在查询中转换为 nvarchar，CDC 会丢字符时在发现阶段告警；检查 CDC 是否开启，错误中给出开启它的 SQL；作业按键范围分块。
- **完成标准**：fit 的 `sync/mssql` 源测试移植后针对假服务器通过；与 SQL Server 2019 和 2022 互通：写入下的快照及
  之后的变更在随机终止后与表一致，CDC 和变更跟踪都如此；运行中被捕获的表被完整读取并跟随；新增列为 DDL 记录；未被
  捕获的表使连接测试失败并给出 `sp_cdc_enable_table` 调用。
- **涉及**：`akit-sync-mssql`、`akit-config`（`sync/mssql.rs`）、`akit`、`tests/compat`、`docs/reference`。
- **fit**：`sync/mssql/source.go`、`snapshot.go`、`cdc.go`、`ct.go`；I216。
- **状态**：已完成（2026-11-30）；见进展日志。

### I208 同步：SQL Server 作为目标

- **做**：fit 的 I217：目标 `mssql`，按键的 `MERGE` upsert 和删除，成段插入用批量加载，读取表的列并把值转换为
  列类型，检查点保存在目标自己的表中、与批次在同一事务内从而恰好一次，作业使用并行目标。
- **完成标准**：fit 的目标测试移植后通过；互通：随机分批并从更早记录重写的变更最终与变更结果一致，随机终止的流水线
  与不终止的运行相同，所有类型复制一致，SQL Server 到 SQL Server。
- **涉及**：`akit-sync-mssql`、`akit-config`（`sync/mssql.rs`）、`tests/compat`、`docs/reference`。
- **fit**：`sync/mssql/sink.go`；I217。
- **状态**：已完成（2026-11-30）；见进展日志。

### I209 同步：Doris 和 StarRocks 作为目标和源

- **做什么**：按 I173 的做法，在新 crate `akit-sync-doris` 中实现 fit 的 I218；一个模块 `doris` 服务两个系统，
  `flavor`（`doris`、`starrocks`）决定删除列和部分更新的请求头，这是两者唯一的区别。目标 `doris`：一个批次中同一张表
  （`table` 模板，`{namespace}`、`db.table` 或 `database`）的每一段记录是一次 Stream Load，`PUT
  /api/{db}/{table}/_stream_load`（各部分按 Go 的 `PathEscape` 转义），经由 akio 的异步客户端（照搬 I177 的做法：
  角色的引擎或目标自己的引擎，写入线程以 `timeout`（60 s）等待，连接最多 10 s，`Ctx` 取消请求，应答最多读 16 MiB）。
  `urls` 从上次应答的那个开始轮流使用（连接错误、超时、502、503、504 时换下一个）；基本认证（`username`、
  `password_env`）；TLS（`ca_file`、`cert_file`、`key_file`、`server_name`）；`properties` 作为请求头随每次导入发送，
  不能是目标自己设置的，也不能是 `Authorization`、`Content-Type`、`Content-Length`、`Host`。FE 的重定向（301、302、
  303、307、308，最多三次）由连接自己跟随，而不是 akio 的客户端（它跨源时丢弃 `Authorization`），带着凭据和请求体，
  从不从 https 跳到 http；408、429、5xx 和没有应答时按 fit 的退避（200 ms 起倍增到 30 s，或按秒数的 `Retry-After`）
  共发送五次。行用 JSON（Doris 上每行一行，`read_json_by_line`；StarRocks 上一个数组，`strip_outer_array`）或 CSV
  （`enclose` 为 `"`、`escape` 为 `\`，Doris 上 `trim_double_quotes`，null 为 `\N`，StarRocks 为 `\\N`），时间写成
  `time_zone` 中的 `DATETIME` 文本，日期写成 `DATE`，字节用 base64；导入列出列名，即这一段各行列名的并集
  （`columns`）；删除是删除前的行（或键），`__DORIS_DELETE_SIGN__` 或 `__op` 置 1，只在含删除的段里发送该列；
  `deletes: "ignore"`；`partial_columns` 发送 Doris 的 `partial_columns` 或 StarRocks 的 `partial_update`；
  `Expect: 100-continue`。每段受 `max_request_bytes`（16 MiB）限制，超过它的一行使其记录失败。标签：`label_prefix`
  （`fit`）、`_` 和 40 位十六进制，即对数据库、表、首尾记录的 origin（或位置，按最近的一个定位）和条数做的 SHA-256，
  与 fit 的字节相同；`Success` 和 `Publish Timeout` 算作已导入，`Label Already Exists` 的旧导入为 `FINISHED`、
  `VISIBLE` 或 `COMMITTED` 时算作已导入，仍在运行时再次询问；因数据被拒绝的导入（被过滤的行、数据质量、JSON 解析）
  对半拆分，直到找到那条记录，它永久失败，之前的已导入；其他错误由流水线重试。`test` 请求 `/api/health`。源
  `doris`：通过 MySQL 协议（FE 的 `address`，`127.0.0.1:9030`，使用 akit-sync-mysql 客户端的公开 API，`tls` 时使用
  TLS）按键集读取表或查询，`SELECT * FROM (inner) AS __fit WHERE (c > x) OR (c = x AND k > y) ORDER BY c, k LIMIT
  page_rows`（10,000），边界为 SQL 字面量；有 `cursor` 时之后每隔 `poll_interval`（5 s）轮询；`snapshot: "never"` 从
  `MAX(cursor)` 之后开始；行是 insert，或按 `deleted_column` 是 delete；`DATETIME` 游标作为提交时间；值的类型同 fit
  的 `syncmysql.WireValue`。检查点与 fit 的字节相同（`{"after":["literal",...]}`），读回时检查每个字面量。`test` 执行
  `SELECT 1` 和带 `LIMIT 0` 的内层查询。参数在 akit-config 中读取（`sync/doris.rs`、`Source::Doris`、
  `SinkModule::Doris`），不再作为尚不支持而拒绝。
- **完成标准**：fit 的 `sync/doris` 测试移植后通过（`sink_test.go`：经替身 FE 重定向到替身 BE 的 JSON、StarRocks 和
  CSV 导入，标签作为已导入被拒绝，拆分找出坏行，Stream Load 的各种应答，记录错误，标签；`source_test.go`：分页、
  续读、轮询、删除、`snapshot: "never"`、错误、值；`mini_test.go`：客户端对一个小 MySQL 服务器），标签对照 fit 的
  `Label` 检查；fit 的互通测试（`test/sync/olap_test.go`）移植为 `#[ignore]`，针对 `AKIT_SYNC_DORIS_URL`/`_ADDR` 和
  `AKIT_SYNC_STARROCKS_URL`/`_ADDR` 指定的服务器，在基准主机上对 Doris 2.1.10 和 StarRocks 3.4.8 于 epoll 和 io_uring
  上运行。
- **涉及**：`akit-sync-doris`（新）、`akit-config`（`sync/doris.rs`、`sync.rs`）、`akit`（`sync_registry`）、
  `tests/compat`、`docs/reference`、`tools/config-reference-notes.json`。
- **fit**：`sync/doris`（`sink.go`、`source.go`、`values.go` 及其测试）、`sync/internal/fibrest`、
  `test/sync/olap.sh`、`test/sync/olap_test.go`；I218。
### I210 同步：Loki 和 OpenTelemetry 日志作为目标

- **做**：按 fit 的两个包，在两个 crate 中实现 fit 的 I219：`akit-sync-loki`，即目标 `loki` 以及各日志目标共用的部分
  （fit 的 `sync/internal`：`rest`，fibrest 的连接；`tmpl`，记录模板和字段所含的时间；`pb`，手写的 protocol buffers），
  以及建在其上的 `akit-sync-otlp`，即目标 `otlp_logs`。连接（`rest::Conn`）与 I177 一样通过 akio 的异步 HTTP 客户端
  （照搬 `conn.rs` 的模式：角色的 engine 或自己的 engine；写入者的线程等待，绝不是 I/O 线程，`Ctx` 结束时放弃；每个请求受
  `timeout` 限制，60 s，连接最多 10 s，应答最多 16 MiB，不跟随重定向）：依次尝试 `urls`（先用上次应答的，遇到连接错误、
  超时、502、503 或 504 换下一个），来自环境变量的 basic 或 bearer 凭证，自带 CA、客户端证书和服务器名的 TLS；没有应答、
  408、429 和 5xx 时重发请求，共五次，等待从 200 ms 翻倍到 30 s，或按以秒计的 `Retry-After`（最多 30 s），在 `Ctx` 的
  sleep 上等待，之后交给流水线的重试。目标 `loki`：推送 API（`/loki/api/v1/push`），用 akio-snappy 压缩的 logproto
  `PushRequest`（原始 Snappy，与 Promtail 和 Alloy 相同）或 Loki 的 JSON（`encoding`）；记录的行由其编解码器生成（默认
  `line`，去掉末尾换行）；时间取 `timestamp_field`（时间、日期、按大小判断的 Unix 秒到纳秒、RFC 3339 或文本中的数字，
  与 fit 的 `TimeOf` 相同），否则取提交时间，再否则取写入的时间，一批中相隔一纳秒；流的标签由 `labels` 模板生成
  （`{field}`、`{$namespace}`、`{$op}`、`{$source}`、`{$key}`、`{$commit_time}`；默认 `{"job": "akit", "namespace":
  "{$namespace}"}`，fit 的 job 按决定 037 改名），按名字排序，值为空的标签省略，一个都没有的记录永久失败；标签值与前一条
  相同时沿用前一条的流；`structured_metadata` 同理；一批按顺序推送，同一租户（`tenant`，或 `tenant_field` 的值，作为
  `X-Scope-OrgID`；含换行或 `|` 的记录失败）的每一段一个请求，最多 `max_request_bytes`（1 MiB），每个流的条目在请求内按
  时间稳定排序；被以 400 或 413 拒绝的推送对半拆分，直到找到被拒绝的那一条，它永久失败，之前的已推送；超过上限的行立即失败。
  其连接测试以该租户推送一个没有条目的流。目标 `otlp_logs`：OTLP/HTTP 的 `ExportLogsServiceRequest`，发往 `/v1/logs`
  （URL 不以它结尾时添加：要么全部、要么都不），protobuf 或 JSON（`encoding`），除非 `compression` 为 `none`，用
  akio-deflate 做 gzip；`headers_file` 的头字段随每次导出发送；记录的 body 是其编解码器生成的行，或作为带类型 `AnyValue`
  的行（`body row`：超出 int64 的 uint、decimal、时间、日期和 JSON 作为文本；NaN 只在 JSON 中拒绝）；时间取
  `timestamp_field` 或提交时间，都没有则不设，观察时间为导出的时间；严重级别取 `severity_field`（文本按 OTLP 的编号从
  `trace` 到 `emerg` 编号并保留文本，或 1 到 24 的数字）；`trace_id_field` 和 `span_id_field` 须为 32 和 16 个十六进制
  数字，否则记录失败；属性和资源属性由模板生成（默认 `akit.namespace` 和 `akit.op`，决定 037），同一资源的记录一起导出，
  带 `service.name`（`service_name`，默认 fit 的 `fit`：v1 冻结承诺了它）和 `service.version`（akit 的），scope 为
  `akit`；一批按最多 `max_request_bytes`（4 MiB）的请求导出，被以 400 或 413 拒绝的拆分直到找到那条记录；部分成功在
  `sync` 日志中警告；连接测试为一次空导出。参数在 akit-config（`sync/loki.rs`、`sync/otlp.rs`：`SinkModule::Loki`、
  `SinkModule::OtlpLogs`，记录模板在读取配置时解析）中读取，不再以“尚不支持”拒绝；fit 的示例 `sync-files-to-loki` 现在有效。
- **完成标准**：fit 的 `sync/loki` 和 `sync/otlp` 测试针对 127.0.0.1 端口上解码两种编码的替身接收方移植通过（流、标签、
  元数据、租户、时间、拆分找到的坏记录、拒绝、部分成功、带类型的 body、路径和头字段）；推送的请求体与 fit 的 `appendProto`
  和 `appendJSON` 逐字节相同（由经 `go test -overlay` 加入 fit 包中的测试打印）；连接的 URL 轮换、凭证、带 `Retry-After`
  的重试、请求中和退避中的停止；针对 akio TLS 服务器的 TLS；各一条经注册表的流水线；fit 的互通测试
  （`test/sync/obs_test.go`：`TestLokiPush`、`TestLokiFilesAcrossKills`、`TestOTLPExport`、`TestOTLPFilesAcrossKills`）
  移植并以 `AKIT_SYNC_LOKI_URL`、`AKIT_SYNC_OTLP_URL` 和 `AKIT_SYNC_OTLP_FILE` 控制的 `#[ignore]` 标注，在基准主机上针对
  Loki 3.5.5 和 OpenTelemetry Collector contrib 0.137.0 以 epoll 和 io_uring 通过。
- **涉及**：`akit-sync-loki` 和 `akit-sync-otlp`（新）、`akit-config`（`sync/loki.rs`、`sync/otlp.rs`、`sync.rs`）、
  `akit`（`sync_registry`）、`tests/compat`、`docs/reference`。
- **fit**：`sync/loki`、`sync/otlp`、`sync/internal/fibrest`、`sync/internal/pb`、`sync/internal/tmpl`（`record.go`）、
  `test/sync/obs_test.go`、`test/sync/obs.sh`、`test/sync/otelcol/config.yaml`；I219。
### I211 同步：InfluxDB 和 TDengine 作为目标

- **做什么**：在两个新 crate 中实现 fit 的 I220，一个 crate 对应 fit 的一个包：`akit-sync-influxdb`（`sync/influxdb`）和
  `akit-sync-tdengine`（`sync/tdengine`），后者使用前者，如同 fit 的 tdengine 包使用其 influxdb 包。两者共用的客户端是
  fit 的 `sync/internal/fibrest` 的单 URL 版（`akit_sync_influxdb::rest`，照搬 I177 的 `conn.rs` 模式：akio 的异步客户端，
  运行在角色的 engine 或自己的 engine 上，写入者的线程等待应答，`Ctx` 结束时放弃；每个请求 `timeout`（30 s），连接最多
  10 s，应答最多读 1 MiB，不跟随重定向；TLS 支持 `ca_file`、客户端证书和 `server_name`；408、429、5xx（以及连接错误）按 fit
  的退避重试五次，200 ms 起翻倍到 30 s，或按应答的 `Retry-After`，在 `Ctx` 上等待；`write_finding`：被拒绝的批次逐条重写以
  找出被拒绝的记录，该记录永久失败，因为点是幂等的所以安全）。记录到点的映射和行协议在 influxdb crate 中（`point`）：
  measurement 来自模板（`{namespace}`、`{$namespace}`、`{字段}`、`{{`），tag（排序，取文本；缺失、null 或为空的略去）和
  field 来自行（`fields` 省略时为除 tag 和 `time_field` 外的所有字段，略去 null，没有 field 的点失败），时间取自
  `time_field`（time、date、Unix 纳秒、RFC 3339）或提交时间，或写入时的时间；值按 fit 的写法（int 加 `i`，uint 加 `u`，
  InfluxDB 1 用 `i` 并拒绝超出 int64 的值，TDengine 用 `i64`、`u64`、`f64`；浮点按 Go 的 `'g'`，decimal 作为浮点，拒绝 NaN 和
  无穷；其他值为其文本的字符串，bytes 用 base64，map 和 array 用普通 JSON），名称和 tag 转义，拒绝换行和结尾的反斜杠，时间
  截断到 `precision`。目标 `influxdb`：API v2（`/api/v2/write`，`org`、`bucket`）、v3（`/api/v3/write_lp`，`database`，
  `accept_partial=false`）或 v1（`/write`，`database`、`retention_policy`），`Authorization: Token`（v2、v1）或
  `Bearer`（v3）来自 `token_env`，或 v1 的基本认证；gzip 压缩（`gzip`，默认开启），每个请求最多 `max_request_bytes`
  （4 MiB），400、413、422 视为拒绝；删除和 DDL 略去（`deletes` 为 `skip`）或失败（`fail`）；`test` 列出 bucket（v2）、
  数据库（v3）或执行 `SHOW DATABASES`（v1）。目标 `tdengine`：`schemaless` 模式把 TDengine 风格的行写到 taosAdapter 的
  `/influxdb/v1/write?db=&precision=`；`sql` 模式每个请求一个 `INSERT INTO`、每条记录一个子句
  `` `db`.`sub` USING `db`.`stable` (tags) TAGS (...) (ts, columns) VALUES (...) ``，发往 `/rest/sql`，子表名来自
  `subtable` 模板，或 `t_` 加序列的 MD5，值写成 SQL 字面量（字符串用 `\'` 和 `\\` 转义，拒绝 NUL，bytes 用 base64）；基本
  认证；每个请求最多 `max_request_bytes`（1 MiB，TDengine 的 `maxSQLLength`）；读取 TDengine 的错误（`/rest/sql` 200
  应答中的 `code` 和 `desc`，schemaless 500 应答中的 `[0xNNNN]`）：0x216、0x2600-0x26ff（表或数据库不存在的 0x2603、
  0x2662 除外）和 0x3000-0x3fff 视为拒绝，其他重试；`test` 在数据库中执行 `SELECT SERVER_VERSION()`。两个目标都可并行写入
  （作业的写入者）。参数在 akit-config 中读取（`sync/influxdb.rs`、`sync/tdengine.rs`、`SinkModule::Influxdb`、
  `SinkModule::Tdengine`），带上 fit 的 `Provision` 中不需要环境变量和文件的检查，不再作为尚未支持而拒绝；密钥和 TLS 文件
  在模块加载时读取。
- **完成标准**：fit 的 `sync/influxdb` 和 `sync/tdengine` 测试移植后在 127.0.0.1 端口上的替身上通过（行与 fit 测试期望的
  逐字节一致，各 API 的路径、查询和头，拒绝定位到其记录，批次拆分，坏记录，参数的拒绝，行协议的值、风格、精度和时间，
  INSERT 语句，TDengine 的应答），fit 的客户端测试（`fibrest_test.go`：重试、`Retry-After`、等待时取消、
  `WriteFinding`），以及 fit 的互通测试（`test/sync/tsdb_test.go`）移植并 `#[ignore]`，针对 `AKIT_SYNC_INFLUX2_URL`
  （带 `_TOKEN`）、`AKIT_SYNC_INFLUX3_URL` 和 `AKIT_SYNC_TDENGINE_URL`（带 `_PASSWORD`）指定的服务器，在基准主机上对
  InfluxDB 2.7、InfluxDB 3 Core 和 TDengine 3.3.6 在 epoll 和 io_uring 下通过：一个批次写入后，再从其中间和开头重写，每个点
  只留一个并取最后的值，类型错误的点单独在其记录处失败。fit 的 MQTT 到 InfluxDB 测试等待 I205。
- **涉及**：`akit-sync-influxdb`、`akit-sync-tdengine`（新）、`akit-config`（`sync/influxdb.rs`、`sync/tdengine.rs`、
  `sync.rs`）、`akit-sync`（`json::append_float` 和 `json::parse_time` 改为公开）、`akit`（`sync_registry`）、
  `tests/compat`、`docs/reference`。
- **fit**：`sync/influxdb`、`sync/tdengine`、`sync/internal/fibrest`、`sync/internal/tmpl` 及其测试，
  `test/sync/tsdb_test.go`、`test/sync/obs.sh`；I220。
- **状态**：已完成（2026-11-30）；见进展日志。

### I212 同步：向量数据库作为目标：Milvus 和 Qdrant

- **做**：按 fit 的两个包，在两个 crate 中实现 fit 的 I221 的目标：`akit-sync-qdrant`，即目标 `qdrant` 以及各向量目标共用的
  部分（fit 的 `sync/internal/vecutil`，连同它们用到的 `fibrest` 和 `tmpl` 部分：`vecutil`），以及建在其上的
  `akit-sync-milvus`，即目标 `milvus`；两者都通过 akit-sync-loki 的 `rest::Conn`（fibrest 的连接，I210：akio 的异步 HTTP
  客户端，写入者的线程等待，绝不是 I/O 线程，`Ctx` 结束时放弃；每个请求受 `timeout` 限制，30 s，连接最多 10 s；自带 CA、
  客户端证书和服务器名的 TLS；不跟随重定向）发往各自唯一的 `url`，与 fit 一样使用数据库的 REST API（Qdrant 的 REST API、
  Milvus 2.4 的 RESTful API v2；都不用 gRPC）。目标 `qdrant`：insert 和 update 以行的 `vector_field`（`embedding`：int、
  uint、float 和 decimal 的数组，或数字数组的 JSON；NaN、无穷、空数组或其他值使该记录失败）作为 `vector_name` 指定的命名
  向量或集合唯一的向量，以行的其余字段（或 `payload` 的字段）作为普通 JSON，upsert 一个点
  （`PUT /collections/<c>/points?wait=true`）；delete 删除它（`POST .../points/delete?wait=true`）；点 ID 来自键：单个不小于
  0 的 int 或 uint 原样，单个 UUID 字符串原样转小写，其他键为其文本（fit 的 `vecutil.KeyText`：map 的值以 `:` 连接，`\` 和
  `:` 转义，字节为 base64）的 SHA-256 前 16 字节生成的 UUID，版本 8，每次相同；`api-key` 头来自 `api_key_env`；400、413 或
  422 为拒绝；连接测试为对集合的 `GET`，`collection` 为模板时对集合列表的 `GET`。目标 `milvus`：把行 upsert 为实体
  （`/v2/vectordb/entities/upsert`），`primary_key`（`id`）由键设置（单个 int 或 uint 为 `Int64`，其他键的文本为
  `VarChar`），带行的其余字段（或 `fields` 的字段），给出 `database` 时在其中；delete 按 `pk in [...]` 删除
  （`/v2/vectordb/entities/delete`），键按集合主键的类型书写，该类型由目标在集合第一次删除时描述（`collections/describe`）
  并保留（最多 1,024 个集合，超过时清空；fit 全部保留），Milvus 应答 100（集合尚不存在）时不保留；`token_env`（API key 或
  `user:password`）或 `username` 与 `password_env`，作为 `Authorization: Bearer` 发送；没有应答、408、429、5xx 和 Milvus
  的代码 1 到 9（繁忙）时重发请求，共五次，等待从 200 ms 翻倍到 30 s 或 `Retry-After` 的秒数，在 `Ctx::sleep` 上等待；
  400、413、代码 1100 或 1800 到 1899 为拒绝，其他代码为可重试的错误；连接测试描述集合，或列出集合。两者：一批按每个 ID
  的最后一条记录裁剪（fit 的 `vecutil.Last`），按集合（`collection`，由 `{namespace}`（或 `{$namespace}`）和字段组成的
  名称模板，`{{` 为大括号，在读取配置时解析；Qdrant 的拒绝 `/`、`\`、`?` 和 `#`）先删除后 upsert，每个请求最多
  `max_request_bytes`（8 MiB），更大的记录立即失败；被拒绝的请求逐条重写以找到被拒绝的记录（fit 的
  `fibrest.WriteFinding`），它永久失败，由 `on_error` 处理，之前的已写入；DDL 记录跳过；可并行写入。集合由用户创建，目标从
  不创建（fit 的 I221 决定 3）。参数在 akit-config（`sync/qdrant.rs`、`sync/milvus.rs`：`SinkModule::Qdrant`、
  `SinkModule::Milvus`，连接参数合为一个 `VectorConn`，名称模板为 `CollectionPart`）中读取，不再以“尚不支持”拒绝。fit 的
  `embed` 变换在这些目标之后完成（见下）。
- **完成标准**：fit 的 `sync/qdrant`、`sync/milvus` 和 `sync/internal/vecutil` 测试针对 127.0.0.1 端口上保存点和实体的
  替身服务器移植通过（每个 ID 的最后一条记录、删除、命名向量、payload 和字段、字符串键、凭证、找到被拒绝的记录、坏记录、
  点 ID 和主键、删除的键类型、describe 的应答、加载时的错误）；请求与 fit 逐字节相同（由经 `go test -overlay` 加入 fit 包中
  的测试打印）；带 `Retry-After` 的重试、繁忙的 Milvus、请求中和退避中的停止；各一条经注册表的流水线；fit 的互通测试
  （`test/sync/vector_test.go`：`TestQdrantConverges`、`TestMilvusConverges`、`TestMilvusDeleteKeyTypes`，以及去掉
  `embed`、由 `fields` 变换设置向量的 `TestEmbedToVectorsAcrossKills`）移植并以 `AKIT_SYNC_QDRANT_URL`、
  `AKIT_SYNC_MILVUS_URL` 和 `AKIT_SYNC_MILVUS_TOKEN` 控制的 `#[ignore]` 标注，在基准主机上针对 Qdrant 1.15.4 和 Milvus
  2.5.17 单机版以 epoll 和 io_uring 通过。
- **涉及**：`akit-sync-qdrant` 和 `akit-sync-milvus`（新）、`akit-config`（`sync/qdrant.rs`、`sync/milvus.rs`、
  `sync.rs`）、`akit`（`sync_registry`）、`tests/compat`、`docs/reference`、`tools/config-reference-notes.json`。
- **fit**：`sync/qdrant`、`sync/milvus`、`sync/internal/vecutil`、`sync/internal/fibrest`（`WriteFinding`、`Secret`）、
  `sync/internal/tmpl`（`Parse`、`Expand`、`Static`）、`test/sync/vector_test.go`、`test/sync/obs.sh`；I221（含
  `sync/embed`）。
- **`embed`**（fit 的 I221 的变换，2026-11-30 完成）：crate `akit-sync-embed`，在流水线分发线程上运行的
  `BatchTransform`。对行中有 `fields` 之一的每条 insert、update 和 message，各文本以 `separator` 连接，
  `POST {url}/embeddings`（OpenAI 的 API：`model`、`input`、`encoding_format: float`，给出时还有 `dimensions`，请求体与
  Go 的 `json.Marshal` 写 fit 的映射相同）应答的向量设入 `into`（`embedding`）；没有这些字段的记录、delete、DDL 以及行不是
  映射的记录原样通过。批次中未缓存的文本各发一次，每个请求 `batch_records`（64）条，同时 `max_parallel`（4）个（分发线程和
  该批次自己的作用域线程，各自经 `rest::Conn` 等待 akio 的异步客户端，`rest::Conn` 为此新增 `with_tls` 和
  `with_max_response_bytes`），`attempts`（3）次并用 fibrest 的退避，`timeout`（30 秒），应答最多 64 MiB，向量最多
  65,536 个数；失败的请求使其记录失败（`on_error`），被拒绝的（400、413、422）逐条文本重新请求；超过 `max_text_bytes`
  的文本使其记录失败；向量按模型、维数和文本的 SHA-256 缓存，在 `cache_bytes`（32 MiB）之内，最少使用的先丢弃；密钥取自
  `api_key_env`，以 `Authorization: Bearer` 发送。未给出 `url` 时，调用配置中所写的 `llm.proxy` 的 API，走回环地址，API
  有证书时固定（pin）该证书：akit-config 在合并配置文件时把 `llm.proxy.api` 的地址和证书交给每个这样的 `embed`
  （`EmbedProxy`），配置没有带 `api` 的 `llm.proxy`（fit 的 `Provision`）或其端口为 0 时拒绝该配置。akit-sync 新增
  `Registry::transform_of`（由其配置构造的变换，与 `sink_of` 相同）和 `Transform::bind`（本次运行的 `Ctx`），使停止时
  请求随即放弃。测试：fit 的 `TestEmbed`、`TestFailures`、`TestLLMProxy`（针对 akio TLS 服务器固定证书）、
  `TestProvisionErrors` 和 `TestCache` 针对 0 端口上的替身 API 移植；请求体与 Go 的逐字节比较；请求中的停止；一条流水线
  （`generate`、`embed`、memory，API 的前几次应答为 503）；以及一条经 akit 自己的 `llm.proxy`、hub 和 node 到替身模型的
  流水线（`tests/llm_proxy.rs`）。fit 的示例 `sync-postgres-to-vectors` 现在有效。
- **状态**：已完成（2026-11-30），`embed` 也已完成；见进展日志。

### I213 同步：第二轮的家族、CI 和文档

- **做什么**：fit 的 I222 的其余部分（矩阵的第二轮属于 I199，决策 343）：fit 的 `test/sync/run.sh` 即 akit 的
  `tests/sync/run.sh`，按家族（`search`、`mysql`、`postgres`、`mongo`、`kafka`、`tidb`、`mq`、`mssql`、`olap`、`obs`、
  `matrix`）经各家族自己的脚本运行互操作测试；akit 的测试此前交给 fit 脚本的 search 和 obs 家族的服务器，放在
  `tests/sync/search.sh` 和 `tests/sync/obs.sh` 中；fit 的 `TestEmbedPostgresAcrossKills` 和 `TestInfluxDBFromMQTT` 放在
  `tests/sync-matrix` 中；一个 CI 工作流，每个家族一个作业，矩阵三个作业；指南的互操作一节。fit 在 I222 中的测试框架场景
  （`rabbitmq-kafka`、`mqtt-kafka`、`mssql-kafka`、S6-S10）已属于 I200，其运行属于维护者（规则 30）。
- **完成标准**：每个家族经 `tests/sync/run.sh` 在基准机上通过；工作流属于 CI；指南说明互操作如何运行。
- **涉及**：`tests/sync/run.sh`、`tests/sync/search.sh`、`tests/sync/obs.sh`、`tests/sync/otelcol`、`tests/sync-matrix`、
  `.github/workflows/sync-interop.yml`、`docs/guides/sync.zh-CN.md`。
- **fit**：`test/sync/run.sh`、`test/sync/obs.sh`、`test/sync/vector_matrix_test.go`、`test/sync/iot_test.go`、
  `.github/workflows/ci.yml` 的 `sync-interop`、`sync-matrix.yml`；I222。
- **状态**：已完成（2026-12-01；决策 344-347）；见进度日志。

## 跟进 fit 的控制台

### I214 控制台更新到 fit 352b70dc

- **做什么**：fit `352b70dc`（2026-12-03）的工作台和配置 schema，兼容性闸门的固定点随之移动
  （`tests/compat/update-fixtures.sh`）：重新设计（分节、主题、拖放区、旧页面保留在 `/legacy/`）、每次保存先审核再发送
  （fit 的 I243）、模块的路由在模块内编辑（I245）、常用设置在前（I246，schema 的 `x-akit-common`）、助手的状态行，以及
  隐藏本构建没有的功能的页面。akit 一侧：`GET /api/workbench` 的 `built`（`ROLES` 的 ID 和构建可能省去的 Admin API 部分：
  `cache`、`cache.prefix`、`sync`；角色自己的控制台为 `null`）；页面工具 `page_fill`（级别 `edit`；akit 先按 fit 的
  `checkPageFill` 检查，页面再检查），`page_edit` 只在页面编辑配置时提供，`page_fill` 只在页面显示表单时提供；内置技能
  `change-review`。fit 新增的处理器 `webdav` 在 I216 之前作为尚未支持而拒绝（`FIT_HANDLERS`）。
- **完成标准**：闸门在新固定点通过；助手的测试覆盖 `page_fill` 的检查、表单页面提供的工具和 `change-review` 的运行；
  `/api/workbench` 回答 `built`。
- **涉及**：`crates/akit-admin/console`、`crates/akit-admin/src/console/files.rs`、
  `crates/akit-admin/src/console/server.rs`、`crates/akit-admin/src/server.rs`、`crates/akit/src/lib.rs`、
  `crates/akit/src/main.rs`、`crates/akit-assistant/src/pagetools.rs`、`crates/akit-assistant/skills/change-review.md`、
  `crates/akit-config/src/model.rs`、`tests/compat`、`docs/guides/console.zh-CN.md`。
- **fit**：`app/workbench/web`、`admin/apps.go` 的 `builtRoles`、`assistant/pagetools.go`、
  `assistant/skills/change-review.md`；I243、I245、I246、4ba5bc0f、366cae11、59298825。
- **不在此处**：fit 的 I244（模块代码只随模块链接）是 I215；WebDAV（fit 的 I237-I242）是 I216-I221。
- **状态**：已完成（2026-12-03；决策 351-354）；见进度日志。
### I215 模块的代码只随模块链接

- **原因**：用户要求（2026-12-03）akit 跟随 fit 的 I244（fit 的决定 038）：挑选 fit 模块的
  `main` 只链接这些模块。akit 的 `akit build -without` 把 crate 的模块排除在注册表之外，但
  `akit` crate 和 `akit-admin` 直接依赖每个可选 crate（它们的 Admin API 端点、控制台接线和命令），
  所以只有静态文件和代理的 akit 也链接了全部代码（[决定 045](decisions/045-optional-modules-link-alone.zh-CN.md)）。
- **做什么**：核心 crate `akit-module` 中的注册表：`Package`（角色、列在 `akit help` 中的
  `Command`、`akit validate`、`run` 和重载所做的配置检查、`GET /node` 的能力、拿到 `AdminSetup`
  并返回它所启动之物 `Running` 的 `admin` 钩子，如 fit 的 `cli.RegisterRunHook`），包之间的
  `Extras`，以及命令共享的东西（`flags`、`adminclient`）。akit-admin 自己的扩展点：
  `Options::json_endpoints`（立即应答，请求体按配置读取）、`drift`（`/config/check`）、
  `capabilities`、`assistant`（构造器，`akit_admin::assistant`）。按 Rust 的方式移动（没有
  `init`：`akit::standard()` 列出各包，每个都在 `akit` crate 以其 crate 命名的 Cargo feature
  之后）：`akit bt` 和端点移到 akit-bittorrent；`akit sync` 移到 akit-sync（带连接器的角色在
  akit 的 `standard` 中）；`akit media-token` 和媒体端点移到 akit-media；`akit cluster`、管理端和
  成员的链接移到 akit-cluster；`/cache`、`/cache/purge` 和缓存区的漂移移到 akit-cache；助手移到
  `akit_assistant::attach`；隧道、LLM 和 WebRTC 角色的包移到各自的 crate。`akit build -without`
  关闭这些 feature。
- **完成标准**：`akit` 的核心（无 feature）、akit-admin 和 akit-module 不链接可选 crate
  （`tests/no_optional_deps.rs`）；标准 akit 的行为与之前相同；不带某个 crate 的构建对它的路径
  回答 404，不认识它的命令，并拒绝需要它的配置且指出其名；`docs/modules.md` 的 `-without` 只有
  一行。
- **涉及**：`crates/akit-module`（新）、`crates/akit`（`standard.rs`、`main.rs`、`build.rs`、
  feature）、`crates/akit-admin`（`assistant.rs`、`check.rs`、`node.rs`、`server.rs`），以及各
  可选 crate 的包。
- **fit**：`module/admin.go`、`module/command.go`、`module/console.go`、`module/adminapi`、
  `cli/adminclient`、`cli/runhook.go`、`cli/deps_test.go`；I244。
- **状态**：done（2026-12-03；决定 355–365）；见进度日志。


## WebDAV

fit 的 WebDAV 系列（其 I237-I242，2026-12-02 在 fit 获批）在 akit 中的对应，fit 的每个迭代对应一个，顺序相同。
fit 的处理器是 fib 的 `webdav.Handler` 加上 fit 的配置；akit 的是 akio-webdav 的 `WebDav` 加上同样的配置。
akio-webdav 为此缺少的部分（带等待上限的有界线程池、只读服务、隐藏名字、不列目录、XML 请求体、PROPFIND
应答和锁的上限、锁属于其用户、只提供 RFC 4918、PUT 回调、服务器之间共享状态、自建锁系统）是 akio API
请求 A333，已在 akio 的 main 上（`d95e4294`，akio 的 ADR-232），对应 fib 的 A105-A109。配置字段名、默认值、
错误、Admin API 的应答、指标名和 `GET /node` 的 `webdav` 能力都与 fit 一致；fit 固定版本带上 fit 的 WebDAV
schema 之后（I214 升级到 fit `352b70dc`），兼容性门禁会检查配置。

| akit | fit | 内容 |
| --- | --- | --- |
| I216 | I237 | `webdav` 处理器 |
| I217 | I238 | 锁的持有者、`user_dirs`、用户列表 |
| I218 | I239 | Admin API、指标与控制台的 WebDAV 页面 |
| I219 | I240 | 数据面测试、CI 中的真实客户端、指南 |
| I220 | I241 | 实例间共享的锁（Redis） |
| I221 | I242 | 以只读方式经 WebDAV 提供媒体库 |

### I216 WebDAV：`webdav` 处理器

- **做什么**：fit 的 I237。处理器 `webdav`（`http.handlers.webdav`）放在独立的 crate `akit-webdav` 中，
  构建时与其他未选择的模块一样可以不包含它（I215）：`root`（必须是目录）、`prefix`（省略时取路由的
  `match.path`：所有路径共享的 `*` 之前的部分，否则 `/`）、`read_only`、`dotfiles`（默认 `allow`；`deny`
  隐藏以点开头的名字，404，作为目标 403，不在列表中出现；处理器自己的名字无论如何都 403）、
  `max_upload_bytes`、`max_lock_timeout`（1h）、`max_locks`（10000）、`allow_propfind_infinity`、
  `max_propfind_responses`（100000）、`max_xml_bytes`（1 MiB）、`disk_io_timeout`（30s）、`browse`（true）。
  使用 akio-webdav 的 `WebDav` 并设 `extensions(false)`（fit 只提供 RFC 4918），每次文件系统调用都在自有的
  有界线程池上进行（每个 `disk_io_timeout` 一个池，由该超时的所有处理器共享，同 fit 的决策 5），等待超时答
  503 并带 `Retry-After`；`PUT` 流式写入临时文件并改名覆盖目标，积压超过 akio-webdav 的水位时暂停读取。
  配置：按 fit 的检查和消息读取参数，字段列入兼容性门禁的清单，schema 章节的字段。`webdav` 日志器。
- **完成标准**：fit 的 `TestProvisionErrors`、`TestRoutePrefix`、`TestServe`（前缀下的每个方法，工作在池上
  进行）、`TestReadOnly`、`TestDotfilesDeny`、`TestLimits` 和 `TestOffloadRefuses` 作为 akit 的测试在 epoll 和
  io_uring 上通过；fit 模板中的 `webdav` 路由通过 `akit validate`。
- **涉及**：`crates/akit-webdav`、`crates/akit-config`（`webdav.rs`）、`crates/akit`（注册）、`tests/compat`。
- **fit**：`handler/webdav/webdav.go`、`webdav_test.go`；I237。
- **状态**：已完成（2026-12-03；决策 366-371）；见进度日志。

### I217 WebDAV：锁的持有者、`user_dirs`、用户列表

- **做什么**：fit 的 I238。用户是路由中间件放行的人（`basic_auth` 的用户、`client_cert` 的主体、
  `forward_auth` 的用户），由这些中间件为处理器设置（`Context::set_local`），作为 `principal` 交给
  akio-webdav，锁归其用户所有。`read_only_users` 和 `write_users`（同时出现在两者中是配置错误）：共享同一
  状态的两个 `WebDav`，一个可写、一个只读。`user_dirs`：每个用户一个基于 `root/<user>` 的 `WebDav`，在其第一个
  请求时在池上创建，在配置的生命周期内保留，最多 10000 个（超过答 503），所有家目录的锁是一张有上限的表，
  各家目录按名字划分；没有用户、名字不能在所有平台上作为目录名、或与之前服务过的名字只差大小写，答 403。
  fit 的 `AuthenticationAdvised` 给出的路由警告：可写的、或带 `user_dirs` 或 `write_users` 的 webdav 位于没有
  认证中间件的路由上时，由 `akit validate`、`akit run` 和 Admin API 给出警告。
- **完成标准**：fit 的 `TestUserDirs`、`TestUserDirsNotADirectory`、`TestUserLists`、`TestUserListErrors`、
  `TestPrincipal`、`TestAuthenticationAdvised`、`TestScopedLocks` 和 `TestRouteAuthenticationWarning` 作为 akit
  的测试通过。
- **涉及**：`crates/akit-webdav`、`crates/akit-middleware`（给处理器的用户）、`crates/akit-config`（警告）。
- **fit**：`handler/webdav/webdav.go`、`users_test.go`、`routeauth_test.go`；I238。
- **状态**：已完成（2026-12-03；决策 372-375）；见进度日志。

### I218 WebDAV：Admin API、指标与控制台的 WebDAV 页面

- **做什么**：fit 的 I239。每个根目录一个共享，由服务该目录的所有 webdav 处理器持有，只要有配置在服务它就在
  重载之间保留（akio-webdav 的 `state`/`with_state`）：它的锁（重载后仍在，同一目录上的两条路由互相可见）、
  计数（按方法的请求数、上下行字节、成功和失败的 PUT、池的 503）以及用于队列指标的池。Admin API：
  `GET /webdav`、`GET /webdav/locks[?root=]`、`DELETE /webdav/locks/{token}`；指标 `fit_webdav_requests_total`、
  `_bytes_total`、`_puts_total`、`_locks`、`_overloaded_total`、`_pool_queued`；`GET /node` 的 `webdav` 能力，
  经由 Admin API 读取的注册表，不含 `akit-webdav` 的构建完全不带这些；`POST /hash-password`（能力
  `hash_password`），同时最多两个。控制台的 WebDAV 页面是 fit 的 workbench 文件，按 I214 提供其余页面的方式提供。
- **完成标准**：fit 的 `TestShareAcrossReload`、`TestAdminEndpoints`、`TestOffloadRefuses`（统计 503）、admin
  的 `TestAdminExtension` 和 `TestHashPassword` 作为 akit 的测试通过；构建中含 `webdav` 时控制台显示该页面。
- **涉及**：`crates/akit-webdav`、`crates/akit-admin`、`crates/akit-runtime`（注册表）。
- **fit**：`handler/webdav/share.go`、`share_test.go`、`admin/hashpassword.go`、`admin/extension_test.go`、
  `module/admin.go`；I239。
- **状态**：已完成（2026-12-03；决策 376-380），控制台页面随 I214 的重新同步提供；见进度日志。

### I219 WebDAV：数据面测试、CI 中的真实客户端、指南

- **做什么**：fit 的 I240。对经 akit 二进制、位于 `basic_auth` 之后的处理器做规则 18 要求的测试，走 HTTP/1.1
  和 h2c：按长度和 chunked 上传 12 MiB、范围读取、超过 `max_upload_bytes` 的上传答 413 且目标不变、复制和
  Depth infinity 的 PROPFIND；慢上传者和慢下载者存在时 PROPFIND 仍及时应答；上传、下载和 PROPFIND 中途断开，
  不留下临时文件；`basic_auth` 之后的 `user_dirs`；磁盘作为慢上游（`TestSlowDisk`：所有工作线程被占住，其后的
  请求在到达后约 `disk_io_timeout` 答 503 并带 `Retry-After`）。litmus、rclone 和 cadaver 针对 akit
  （`AKIT_WEBDAV_CLIENTS=1`）在单独的 CI 任务中运行。指南 `docs/guides/webdav.md` 及其中文版。
- **完成标准**：测试在 epoll 和 io_uring 上通过；litmus 经 akit 通过所有套件；两个 README 都链接指南。
- **涉及**：`crates/akit/tests`、`crates/akit-webdav/tests`、`.github/workflows`、`docs/guides`。
- **fit**：`test/e2e/webdav_test.go`、`webdav_clients_test.go`、`handler/webdav/slowdisk_test.go`、
  `docs/webdav.md`；I240。
- **状态**：已完成（2026-12-03；决策 381-383）；见进度日志。

### I220 WebDAV：实例间共享的锁

- **做什么**：fit 的 I241。`shared_locks`（`redis`、`prefix`、`name`、`request_timeout`）：共享的锁按 fit 的方式
  存在 Redis 中（令牌到锁的哈希、`<root>\0<token>` 的有序集合、到期时间的有序集合；每个操作是一个在 Redis 时钟
  上运行的 Lua 脚本，按 akio-webdav 的 `MemLocks` 的方式检查冲突，所有实例的锁合计受 `max_locks` 限制），
  作为 akit 自己的 akio-webdav `LockSystem`，每个共享最多 16 个连接，2 秒超时，失败后退避一秒；Redis 不可达时
  答 503 并带 `Retry-After`，GET 和 PROPFIND 照常。此时 Admin API 对 `/webdav/locks` 答 503；`GET /webdav`
  增加 `locks_in`。
- **完成标准**：fit 的 `TestLockConformance`、`TestSharedLocksAcrossInstances`、`TestSharedLocksRedisDown` 和
  `shared_locks` 的错误作为 akit 的测试通过（Redis 在 Docker 中，没有 Docker 时跳过）。
- **涉及**：`crates/akit-webdav`、`crates/akit-config`。
- **fit**：`handler/webdav/redislocks.go`、`redislocks_test.go`；I241。
- **状态**：已完成（2026-12-03；决策 384-387）；见进度日志。

### I221 WebDAV：以只读方式提供媒体库

- **做什么**：fit 的 I242。`webdav` 的 `library`，代替 `root`：基于媒体库目录的 akio-webdav `FileSystem`，可提供
  的条目文件位于其根目录下的路径，多个根合并，每个目录一次性构建目录树；Stat 和列表来自内存；文件经媒体库的
  检查打开（扫描后改动过答 404，超出其根答 403），在媒体库自己的池上进行；只读（`DAV: 1`）；媒体库加载之前
  答 503 并带 `Retry-After`。会写入或加锁的参数与它一起出现时被拒绝。
- **完成标准**：fit 的 `TestLibraryView`、`TestLibraryNotReady`、`TestLibraryPoolBusy` 和 `TestLibraryParams`
  作为 akit 的测试通过。
- **涉及**：`crates/akit-webdav`、`crates/akit-media`（媒体库的文件）。
- **fit**：`handler/webdav/library.go`、`library_test.go`、`medialib/pool.go`；I242。
- **状态**：已完成（2026-12-03；决策 388-389）；见进度日志。

## akio v1.0.0 与 fit 跟进（I222–I233）

### I222 升级 akio 至 v1.0.0 并跟进 fit 近期限流、抗攻击、缓存与 LLM 密钥默认值改动

- **做什么**：将工作区全部 `akio*` 依赖升级至 `tag = "v1.0.0"`（`b773dac40be4351ea3468f47268ead826c5ed46e`），
  `akio` 切换至 `package = "akio-rs"`，工作区 MSRV 提升至 `1.88`，同步 `akit_runtime::AKIO_REV`，并适配
  akio v1.0.0 更严格的安全默认行为（无 `access` 策略时为 `akio-bittorrent` 显式提供允许全部地址的
  peer/tracker filter、HLS 加密密钥不设外部 `uri` 以便内联提供、WHIP/WHEP 会话 DELETE 携带创建凭证、
  RTSP Basic 显式开启 `allow_basic`、TURN 未认证 401/438 质询不带 `SOFTWARE`）。同时跟进 fit
  `f76bc33b..6ddde2ca` 中的近期限流、抗攻击与独立修复：
  - `limits.max_streamed_body_bytes`（默认 1 GiB；省略时若显式写了 `max_body_bytes` 则继承它以兼容旧配置；
    `akit-listener` 区分缓冲与流式请求体上限，并在重载时重建监听器）；
  - 抗攻击限流：`limits.max_chunks`（配置解析校验与重载重建；底层强制上限记入 A334）、
    `limits.max_http2_streams`、`limits.http2_stream_reset_burst` / `limits.http2_stream_reset_rate`
    映射至 `H2Config`，以及 `static` 处理器 `max_ranges`（超出答 416）；
  - 顶层 `cache` 默认配置（`max_size`、`default_ttl`、`lru`；关闭 `lru` 时满片保留已有条目且不再写入内存或磁盘）；
  - HLS `with_query` 在追加新令牌/授权前先剥离签名 URL 与授权查询参数；
  - `llm.proxy` `/proxy/keys/create` 支持可编辑的 `id`、`created_at` 与 `hash`（提供 `hash` 时登记已有密钥而不生成明文），
    含格式与重复 ID 校验。
- **完成标准**：所有改动 crate 与兼容性门禁测试、`cargo fmt`、`cargo clippy --all-targets -- -D warnings` 与
  `cargo deny check` 全部通过。
- **涉及**：`Cargo.toml`、`crates/akit-runtime`、`crates/akit-config`、`crates/akit-listener`、
  `crates/akit-handler`、`crates/akit-cache`、`crates/akit-llm`、`crates/akit-media`、
  `crates/akit-bittorrent`、`crates/akit-webrtc`、`docs/akio-api-requests.*`。
- **fit**：`c94443f8`、`149855c5`（缓存默认值）、`d99a2126`（限流/静态文件）、`6ddde2ca` 及
  `streaming/handlers.go` 凭证参数剥离。
- **状态**：已完成（2026-12-25）；见进度日志。

### I223 隧道传输：KCP、HTTP/2 与每端点多链路

- **做什么**：fit 的 I253 与 I255。为隧道 hub/node/proxy 增加 KCP（`akio-kcp`）与 HTTP/2（`akio-http`）传输
  及共享有界发送队列，并支持按协议配置每端点链路数（`links`）。
- **fit**：I253、I255（`659f336d`）。
- **状态**：已完成（2026-12-26）；见进度日志。

### I224 存储中的 Admin API 令牌与加密 Admin API 隧道

- **做什么**：fit 的 I251 与 I254。在加密存储中签发与管理 Admin/集群 API 令牌（与 `token_file` 并行校验），并支持
  `admin.tunnel` 加密隧道及 API 令牌控制台页面管理。
- **fit**：I251（`1d08ca55`）、I254（`7d587200`）。
- **状态**：已完成（2026-12-26）；见进度日志。

### I225 顶层 `hosts`、共享 `certificates` 与证书 `disabled` 开关

- **做什么**：fit 的 `3dca5f0a` 与 I256–I259。新增顶层 `hosts` 注册表、所有 TLS 监听器共享的顶层
  `certificates`、自动 HTTPS 生成监听器标记，以及证书的 `disabled` 开关（关闭时保留配置）。
- **fit**：`3dca5f0a`、I256–I259（`149855c5`、`e053ae6f`、`afc28f77`、`88b59a0e`、`9b1e5d76`）。
- **状态**：已完成（2026-12-26）；见进度日志。

### I226 ACME CA 预设与 ZeroSSL External Account Binding（EAB）

- **做什么**：fit 的 I262。在 `akit-config` 与 `akit-tls` 中增加 `acme.external_account_binding`（`kid`、
  `hmac_key`，注册账户时签发 HS256 JWS）及命名 CA 目录预设（Let's Encrypt / ZeroSSL / 自定义）。
- **fit**：I262（`ca9c5f63`、`2c9a8574`、`99043dc4`、`06cd4fe8`）。
- **状态**：已完成（2026-12-26）；见进度日志。

### I227 AI 助手：WebDAV 工具、新技能与 `config_sources`

- **做什么**：fit 的 I252。补齐助手提示词、WebDAV 工具、`config_sources` 工具及新增内置技能（`service-discovery` 等）。
- **fit**：I252（`b64bd414`、`dce0e512`）。
- **状态**：已完成（2026-12-26）；见进度日志。

### I228 AI 助手：`write` 权限级别与保存前一律确认

- **做什么**：fit 的 I260 与 I263。实现 `write` 权限级别（`config_write`、`proposal_apply`、`page_save`）、
  确认卡片、`write` 审计记录，以及保存前一律确认（废弃 `confirm_writes` 并兼容旧配置/存储）。
- **fit**：I260（`2190f2ae`..`af66cf16`）、I263（`99046291`..`c203014f`）。
- **状态**：已完成（2026-12-26）；见进度日志。

### I229 AI 助手：`admin_exec` 与集群成员执行

- **做什么**：fit 的 I261。实现 `admin_exec` 工具（`GET` 直接执行、写操作一次确认并审计、受保护路径拒绝、
  与 `config_get` 一致的 JSON 脱敏，以及经集群管理端 `MemberExec` 转发并在集群审计中记录）。
- **fit**：I261（`16b25483`..`131760bf`）。
- **状态**：已完成（2026-12-26）；见进度日志。

### I230 控制台同步与兼容性门禁推进至 fit `6ddde2ca`

- **做什么**：fit 的 I250、I256–I259、版本与配置历史命名（`v<n>-<hash>`）、LLM proxy 创建密钥随机默认值界面
  （`6ddde2ca`）与集群成员控制台切换（`702dfbfc`）。将 `tests/compat/fixtures/PINS` 从 `f76bc33b` 推进至
  `6ddde2ca`，将 `*_POST_PIN` 字段合并回主字段表与 `supported.txt`，重新生成配置参考与 v1 冻结增补，并同步
  `crates/akit-admin/console`。
- **fit**：I250（`913a965a`）、`01975cba`..`6ddde2ca`。
- **状态**：已完成（2026-12-26）；见进度日志。

### I231 监听/角色停用与 AI 助手总开关

- **做什么**：实现 `listeners[].disabled`（保留配置与路由/主机引用但不绑定、不触发端口冲突）、顶层 `disabled`
  （按角色 ID 保留配置但不启动，重载时在 `akit-roles` 中启停且跳过地址冲突检查），以及
  `admin.assistant.enabled`（配置 `admin.console` 时常驻挂载 `ai` 模块，未设 `admin.assistant` 时默认关闭，
  通过 `POST /api/m/ai/state` 实时开关并持久化到 `admin.store`，在 `GET /api/workbench` 返回
  `assistant: {enabled, level}`，关闭时拒绝对话与 MCP 调用）。
- **状态**：已完成（2026-12-27）；见进度日志。

### I232 BitTorrent 分类 `media_library` 完成自动重扫

- **做什么**：在 `akit-config` 中实现 `bittorrent.client.categories[].media_library`（校验其引用的顶层
  `media_library` 存在），并在 `akit-bittorrent` 中于该分类种子下载完成时触发对应媒体库 `Library::rescan`。
  兼容性门禁 80 个夹具除 `examples/https` 跳过外达到 79/79 全部通过（0 refused）。
- **状态**：已完成（2026-12-27）；见进度日志。

### I233 上游 `deny_internal` 与 Kubernetes `allow_external_name_services`

- **做什么**：在 `akit-config`、`akit-upstream`（HTTP/1.1、H2、TCP/HTTP 健康探测）与 `akit-l4`（TCP/UDP
  转发）中实现 `upstreams[].deny_internal`，在发出请求前拦截回环、链路本地（云元数据）、未指定、组播及本机
  地址；在 `akit-config` 与 `akit-provider` 中实现 `providers[].kubernetes.allow_external_name_services`，
  为允许的 ExternalName Service 生成带 `deny_internal: true` 的上游，同时拒绝 `localhost` 与内网 IP 字面量。
- **状态**：已完成（2026-12-27）；见进度日志。
