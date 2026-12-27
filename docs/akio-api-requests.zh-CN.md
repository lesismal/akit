# akit 需要 akio 提供的 API

[English](akio-api-requests.md) | [简体中文](akio-api-requests.zh-CN.md)

本文列出 akit 需要 [akio](https://github.com/lesismal/akio) 提供的东西、原因，以及 akit 打算怎么用
（[规则 21](rules.zh-CN.md#8-akio-不足时)）。文中的名字和签名只是建议，最终形式由 akio 决定。akit 的开发会话可以
自己在 akio 中实现，并遵守 akio 的规则。

这第一份清单来自对照 fit 向 fib 提出的需求
（[fib API 需求](https://github.com/lesismal/fit/blob/main/docs/fib-api-requests.zh-CN.md)）阅读 akio `1.0.0-rc.1`
（提交 `342e14d3`）。每一项都要由第一个需要它的迭代先对照 akio 的代码确认，再修改 akio：某个 API 可能已经以别的名字
存在。

2026-11-23，用户决定 A1–A8 现在就全部加进 akio，而不是等 akit 的迭代用到时再加。每项都在 akio 的独立分支上
实现，动手前先对照 akio 的代码确认；这里的状态先记分支，再记 akit 锁定的 akio 提交。

## 概览

| ID | API | 状态 | 解决的规则 | akit 迭代 |
| --- | --- | --- | --- | --- |
| A1 | 在运行中的引擎上添加、移除和排空 TCP 监听器 | 已在 akio 的 main（`a9a620ab`），已锁定，I22 已使用 | 10、11 | I22、I28 |
| A2 | 每次握手由回调选择服务端证书，回调可以稍后完成 | 已在 akio 的 main（`a9a620ab`），已锁定 | 1、4 | I30、I34 |
| A3 | 在任何 handler 运行之前过滤已接受的连接 | 已在 akio 的 main（`a9a620ab`），已锁定，由 I85 使用 | 11 | I85–I87 |
| A4 | PROXY 协议 v1/v2：接受时解析，拨号时写出 | 已在 akio 的 main（`a9a620ab`），已锁定，I52 已使用 | 12 | I52 |
| A5 | akio-mux 中按 SNI 路由 TLS 而不终结它的规则 | 已在 akio 的 main（`a9a620ab`），已锁定，I52 已使用其 ClientHello 解析器 | 12 | I52、I53 |
| A6 | `akio-x509` 中生成 CSR（以及 `akio-crypto` 中的 JWS 辅助函数） | 已在 akio 的 main（`afbbb521`），已锁定 | 15 | I31 |
| A7 | 不转码即可切分文件的 MP4（ISO BMFF）读取器 | 已在 akio 的 main（`a9a620ab`），已锁定 | — | 媒体库 |
| A8 | TUN 设备 | 已在 akio 的 main（`a9a620ab`），已锁定 | — | VPN |
| A9 | 把 TLS 服务端限制在 TLS 1.2（`ServerConfigBuilder` 的公开 API） | 已在 akio 的 main（`4989cd8b`），已锁定 | 17 | I09 |
| A10 | 立即关闭 HTTP 客户端的空闲连接 | 已进入 akio 的 main 并锁定（自 `0fc8f3a7` 起） | 10、11 | I14、I22、I38 |
| A11 | HTTP/1 客户端请求保留自己的 `Host` 字段（给定空 `User-Agent` 时不发送 `User-Agent`） | 已在 akio 的 main（`a9a620ab`），已锁定 | — | I15 |
| A12 | HTTP 客户端的连接超时也作用于单个地址 | 已进入 akio 的 main 并锁定（自 `6bcd8ad6` 起，akio 的 ADR-154） | 10 | I14、I35 |
| A13 | `Files` 服务调用者给出的路径 | 已在 akio 的 main（`a9a620ab`），已锁定 | 19 | I12、I13 |
| A14 | `Files` 像网关的静态文件 handler 那样应答 | 已在 akio 的 main（`4989cd8b`），已锁定 | 19 | I12、I13 |
| A15 | `Files` 的内存有界，磁盘池有超时 | 已在 akio 的 main（`4989cd8b`），已锁定 | 4、11 | I12 |
| A16 | `Files` 在配置的编码中按客户端的 q 值选择压缩副本 | 已在 akio 的 main（`a9a620ab`），已锁定 | 19 | I13 |
| A17 | `Files` 依次尝试候选路径（`try_files`） | 已在 akio 的 main（`a9a620ab`），已锁定 | 19 | I13 |
| A18 | `Files` 列出没有索引文件的目录 | 已在 akio 的 main（`a9a620ab`），已锁定 | 4、11、19 | I13 |
| A19 | HTTP 客户端请求的请求体边产生边发送，带背压 | 已在 akio 的 main（`60547435`），已固定，I16 已使用 | 5、8 | I16、I17、I18、I49、I75 |
| A20 | HTTP 客户端响应边到达边交付，可暂停和恢复读取 | 已在 akio 的 main（`60547435`），已固定，I16 已使用 | 5、8 | I16、I17、I18、I67 |
| A21 | 服务端请求可暂停其客户端的读取，并在客户端排空时得到通知 | 已在 akio 的 main（`60547435`），已固定，I16 已使用 | 5、8 | I16、I47、I75 |
| A22 | 在运行中的引擎上移除和排空 UDP 监听器 | 已进入 akio 的 main 并锁定（自 `6bcd8ad6` 起，akio 的 ADR-155） | 10、11 | I22、I28 |
| A23 | Unix 域流式监听器（可设套接字文件权限） | 已在 akio 的 main（`4989cd8b`），已锁定 | 11 | I26、I29 |
| A24 | 关闭连接的 HTTP/1 响应，并停止读取已拒绝的请求体 | 已进入 akio 的 main 并锁定（自 `6bcd8ad6` 起，akio 的 ADR-157） | 7、10、11 | I26、I27、I41 |
| A29 | 不分配内存的应答钩子：监听器的观察者，带着请求设下的几个字被调用 | 已进入 akio 的 main 并锁定（自 `6bcd8ad6` 起，akio 的 ADR-158） | 13 | I21、I37、I64 |
| A30 | 监听器接受的打开连接数，与拨出的连接和 UDP 对端分开 | 已进入 akio 的 main 并锁定（自 `6bcd8ad6` 起） | — | I37 |
| A32 | `akio-regex` 模式在哪里匹配、它的分组，以及替换 | 已在 akio 的 main（`e9891b52`），已锁定 | 19 | I40、I48 |
| A33 | 被中间件修改的请求字段和请求目标（`Context::req_mut`） | 已在 akio 的 main（`dad77a7a`），已锁定 | 12、19 | I40、I43、I44、I71 |
| A35 | 按长度分帧的流式 HTTP/1.1 响应 | 已进入 akio 的 main 并锁定（自 `6bcd8ad6` 起，akio 的 ADR-157） | 5 | I16、I67 |
| A36 | HTTP 客户端请求的响应头超时和空闲超时 | 已在 akio 的 main（`4f7169c4`），已锁定，I17b 已使用 | 10 | I17b、I18 |
| A37 | 可在任意时刻取消的 HTTP 客户端请求 | 已在 akio 的 main（`4f7169c4`），已锁定，I17b 已使用 | 3 | I17b、I45 |
| A38 | 能得知客户端离开的分离服务端请求；可在运行时修改的写停滞超时 | 已在 akio 的 main（`4f7169c4`），已锁定，I17b 已使用 | 3、10 | I17b、I49 |
| A45 | 公开的定时器：延迟过后运行一次回调，可从任何线程调度 | 已进入 akio 的 main 并锁定（自 `6bcd8ad6` 起，akio 的 ADR-154） | 1、11 | I35、I31、I52、I54 |
| A48 | 获知请求的结束：响应已完整发出，或等待中客户端已离开 | 已在 akio 的 main（`dad77a7a`），已锁定 | 3、11、13 | I41、I17、I21、I37 |
| A49 | 由中间件限制请求体大小，无论谁读取请求体 | 已进入 akio 的 main 并锁定（自 `6bcd8ad6` 起，akio 的 ADR-157） | 7、11 | I41 |
| A51 | `H2Client` 的流式请求：重置、超时、请求 trailer，以及遇到 `GOAWAY` 时报告失败而不是被遗忘 | 已在 akio 的 main（`f6750e93`，ADR-110），已锁定，I18b 已使用 | 3、10 | I18b、I50 |
| A52 | `H2Client` 按流的背压：暂停流式响应的读取，报告上传队列 | 已在 akio 的 main（`f6750e93`，ADR-110），已锁定，I18b 已使用 | 8 | I18b、I50 |
| A53 | `H2Client` 的连接：遵守并报告服务器的流数上限、连接超时、ALPN 回退到 HTTP/1.1 | 已在 akio 的 main（`f6750e93`，ADR-110），已锁定，I18b 已使用 | 10、11 | I18b、I54 |
| A54 | 空闲的 HTTP/1 连接在宽限期后排空，而非立即关闭 | 已进入 akio 的 main 并锁定（自 `6bcd8ad6` 起） | 10 | I28 |
| A57 | 握手之外可用的根证书：用系统的根证书校验证书链 | 已在 akio 的 main（`4989cd8b`），已锁定 | 1、19 | I32 |
| A58 | HTTP 服务能看到 TLS 连接协商出的 ALPN 协议（或关闭这样的连接） | 已在 akio 的 main（`4989cd8b`），已锁定 | 19 | I32、I34 |
| A63 | `akio-crypto` 中的 bcrypt 密码哈希 | 已在 akio 的 main（`4f7169c4`），已锁定 | 1、4 | I42 |
| A64 | 每个服务端请求上的客户端已验证证书 | 已在 akio 的 main（`4f7169c4`），已锁定 | — | I42 |
| A65 | 由中间件挂起、之后带着上下文恢复的请求 | 已在 akio 的 main（`4f7169c4`），已锁定 | 1、3、4 | I42、I43 |
| A66 | `H2Client` 的请求遵守 `response_header_timeout`、`response_idle_timeout` 和 `CancelToken` | 已在 akio 的 main（`d27e6a20`，ADR-111），已锁定，I18b 已使用 | 3、10 | I17b、I18b |
| A75 | 挂起消息体流式读取的请求，并暂停其消息体的读取直到恢复 | 已进入 akio 的 main 并锁定（自 `6bcd8ad6` 起，akio 的 ADR-159） | 5、7、8 | I42、I43、I44 |
| A78 | 每个连接（TCP 或 UDP 对端）各自的空闲超时，由其处理器设置 | 已进入 akio 的 main 并锁定（自 `6bcd8ad6` 起，akio 的 ADR-155） | 10、11 | I51、I55 |
| A79 | 带各自连接超时的 `Engine::dial` 与 `dial_udp` | 已进入 akio 的 main 并锁定（自 `6bcd8ad6` 起，akio 的 ADR-154） | 10 | I51、I54、I55 |
| A90 | 由调用方自己的响应过滤器设置流式响应的编码，以及保留到响应发出为止的值 | 已在 akio 的 main（`c5cf4353`），已锁定 | 8、11 | I47 |
| A91 | `Files` 为内存中的文件保存压缩副本 | 已在 akio 的 main（`c5cf4353`），已锁定 | 4、12 | I47 |
| A92 | 从磁盘文件发送的消息体按流编码压缩 | 已在 akio 的 main（`4989cd8b`），已锁定 | 1、5 | I47 |
| A93 | HTTP/1 客户端在 `101 Switching Protocols` 时交出连接 | 已在 akio 的 main（`c5cf4353`），已锁定 | 8、9 | I49、I55 |
| A94 | 对 HTTP/2 扩展 CONNECT 的流式 `2xx` 应答即两半各自关闭的隧道 | 已在 akio 的 main（`c5cf4353`），已锁定 | 9 | I49 |
| A105 | 请求的对端是受信任 PROXY 头所指的客户端（akio-http） | 已在 akio 的 main（`e9891b52`），已锁定 | 19 | I52 |
| A108 | HTTP/1 客户端的 TLS 服务器名，代替 URL 的主机名 | 已在 akio 的 main（`e9891b52`），已锁定 | 19 | I54 |
| A109 | 构建 TLS 配置时检查客户端证书的私钥与叶证书相符 | 已在 akio 的 main（`e9891b52`），已锁定 | 19 | I54 |
| A111 | 响应过滤器看到流式消息体发出的字节及其结束方式（消息体旁路） | 已在 akio 的 main（`e9891b52`），已锁定 | 5、6 | I67 |
| A112 | 按 RFC 9110 要求接收方接受的三种格式解析 HTTP 日期 | 已在 akio 的 main（`e9891b52`，ADR-116），已锁定 | 15 | I67 |
| A113 | 在内层过滤器之后运行的响应过滤器（外层过滤器） | 已在 akio 的 main（`e9891b52`，ADR-116），已锁定 | 5 | I67 |
| A117 | 从 `akio` 同时取得 `akio::Pool` 与 `PoolConfig`：应用自己的、有上限的阻塞工作线程池 | 已进入 akio 的 main 并锁定（自 `6bcd8ad6` 起） | 4 | I68 |
| A132 | 代理隧道的上游连接建立后，按所请求的名字和两端地址检查；SOCKS 客户端取受信任 PROXY 头所指的客户端 | 已在 akio 的 main（`8453b60c`），已锁定 | 1、19 | I55 |
| A133 | 代理自己的连接超时，并给出应答（SOCKS5 4、HTTP 504） | 已在 akio 的 main（`8453b60c`），已锁定 | 10 | I55 |
| A134 | 经 HTTP/2 和 HTTP/3 的 CONNECT 隧道（RFC 9113 §8.5、RFC 9114 §4.4） | 已在 akio 的 main（`4989cd8b`），已锁定 | 9、19 | I55 |
| A135 | 拨号 Unix 域流套接字，以及在其上的 HTTP 客户端（akio、akio-http、akio-sys） | 已在 akio 的 main（`0f2c419b`），已锁定 | 1、2 | I58 |
| A148 | 请求到达的地址（监听器的本地地址），HTTP/1.1、h2 和 h3 | 已进入 akio 的 main 并锁定（自 `6bcd8ad6` 起，akio 的 ADR-157） | — | I75 |
| A165 | 插件用的 WebAssembly 运行时：沙箱解释器、宿主 API、WASI preview 1、实例池；Proxy-Wasm 需要的响应钩子 | 已在 akio 的 main（`dad77a7a`），已锁定 | 1、4、11 | I71、I72 |
| A166 | 由别处进行的调用决定时扣住响应头（fit 向 fib 提出的 A41） | 已在 akio 的 main（`dad77a7a`），已锁定 | 1、4 | I72 |
| A167 | 由别处进行的调用逐次过滤响应 body，trailer 在最后一次调用中（fit 向 fib 提出的 A46） | 已在 akio 的 main（`dad77a7a`），已锁定 | 1、4、5、8 | I72 |
| A168 | 只提供先验知识 HTTP/2 的 HTTP 服务端（带 `h2c` 而没有 `http/1.1` 的监听器） | 已进入 akio 的 main 并锁定（自 `6bcd8ad6` 起，akio 的 ADR-174） | 19 | I05、I25、I79b |
| A169 | akio 的服务端拒绝 RFC 9112、RFC 9113 和 RFC 9114 规定为畸形的请求：两个 `Host` 字段、HTTP/2 与 HTTP/3 字段名和值中的非法字节、流式 body 的分帧错误以 400 应答 | 已进入 akio 的 main 并锁定（自 `0fc8f3a7` 起） | 15、19 | I25 |
| A171 | HTTP 客户端请求结束时取消其定时器任务，而不是保留到超时时间 | 已进入 akio 的 main 并锁定（自 `0fc8f3a7` 起） | 11、13 | I15、I18、I25 |
| A172 | TLS 服务端把 server name 为 IP 地址的 ClientHello 视为没有名字，而不是使握手失败 | 已进入 akio 的 main 并锁定（自 `0fc8f3a7` 起） | 19 | I09、I25 |
| A170 | 不经 `Conn::inner` 读取连接的 TCP 计数（以及未读字节），并通过引擎自己的 API 先写数据再拼接 | 已进入 akio 的 main 并锁定（自 `6bcd8ad6` 起，akio 的 ADR-156） | 1、14 | I51b |
| A180 | 让 akio-wasm 的调用更便宜，并与 wazero 对比测量（akio 的 W5） | 已进入 akio 的 main 并锁定（自 `077a6710` 起） | 13 | I71、I72、I76 |
| A200 | 按 RFC 9112 的要求处理 absolute-form 请求目标：以其路径作为请求的路径，以其 authority 作为主机 | 已进入 akio 的 main 并锁定（自 `077a6710` 起，akio 的 ADR-177） | 15、19 | I77 |
| A214 | 所有连接合计排队字节的预算，超出时暂停每个连接的读取（fit 的 `limits.max_pending_bytes`） | 已进入 akio 的 main 并锁定（自 `6bcd8ad6` 起，akio 的 ADR-172） | 8、11 | I79、I79b |
| A215 | 只计入被接受的连接、不计入引擎拨出的连接的连接上限（fit 的 `limits.max_conns`） | 已进入 akio 的 main 并锁定（自 `6bcd8ad6` 起，akio 的 ADR-173） | 11 | I79、I79b |
| A220 | UDP 和数据报监听器上的 accept 过滤器：在为被拒绝的对端建立连接（`udp` 会话、QUIC 连接）之前丢弃它的数据报 | 已进入 akio 的 main 并锁定（自 `9e21ada7` 起，akio 的 ADR-178） | 1、11 | I85、I86 |
| A225 | 对 akio-crypto、akio-tls（连同 akio-x509）、akio-http 的 HTTP/1 和 HTTP/2 解析器以及 akio-wasm 的外部安全审查（不是 API） | 已提出（I80b）：威胁模型的 L15 | 15 | I80、I80b |
| A230 | akio-crypto 中的 Argon2id（RFC 9106）及 BLAKE2b：fit 的 `fitstore` 格式的密钥派生 | 已进入 akio 的 main 并锁定（自 `9e21ada7` 起，akio 的 ADR-179），I93 使用 | 15、20 | I93 |
| A231 | akio-crypto 中的 XChaCha20-Poly1305（HChaCha20 和 24 字节 nonce）：fit 的 `fitstore` 格式的 AEAD | 已进入 akio 的 main 并锁定（自 `9e21ada7` 起，akio 的 ADR-179），I93 使用 | 15、20 | I93 |
| A232 | 由处理函数设置 HTTP 连接的空闲超时并关闭它，并把已接受的连接告诉应用：fit 对未登录连接的限制 | 已进入 akio 的 main 并锁定（自 `9e21ada7` 起，akio 的 ADR-180） | 10、11 | I90 |
| A233 | 关闭终端回显（原始模式）以读取密码 | 已进入 akio 的 main 并锁定（自 `9e21ada7` 起） | 14 | I89 |
| A234 | 单个连接自己的发送队列上限，可高于或低于引擎的 `max_queued_bytes` | 已进入 akio 的 main 并锁定（自 `6151f5c5` 起，akio 的 ADR-181），隧道链路使用 | 8, 11 | I101, I104 |
| A235 | 在握手中按 SHA-256（pin）检查服务器证书、代替证书链和名称检查的客户端 TLS 配置 | 已进入 akio 的 main 并锁定（自 `6151f5c5` 起，akio 的 ADR-182），隧道的 TLS 和 QUIC 链路使用 | 1, 15 | I102, I104 |
| A236 | 在 `WsSender` 上压住和恢复 WebSocket 的读取、得知其发送队列排空、取得对端地址（akio-ws 的客户端和 akio-http 的升级都要） | 已进入 akio 的 main 并锁定（自 `6151f5c5` 起，akio 的 ADR-183），I102c 使用 | 8, 9 | I102c, I104 |
| A237 | 在线程局部变量的析构中调用 `Engine::wait`（以及 `Pool::is_current`）也安全 | 已进入 akio 的 main 并锁定（自 `6151f5c5` 起） | 1, 15 | — |
| A238 | 立即结束 WebSocket、丢弃为它排队的数据、不做关闭握手（`WsSender::abort`） | 已进入 akio 的 main 并锁定（自 `8a9601b9` 起，akio 的 ADR-184） | 8, 10 | I102c, I103b, I104 |
| A245 | QUIC 服务器的握手上限：握手超时，以及进行中的握手数上限、过半后要求 Retry（`ServerConfig::handshake_timeout`、`max_handshakes`） | 已进入 akio 的 main 并锁定（自 `8a9601b9` 起，akio 的 ADR-185） | 10, 11 | I102d |
| A247 | 进程的有效用户（`akio_sys::process::euid`） | 已进入 akio 的 main 并锁定（自 `a8171fda` 起），LLM node 使用 | 14 | I108 |
| A248 | 向进程组发送信号（`akio_sys::process::kill_group`） | 已进入 akio 的 main 并锁定（自 `a8171fda` 起），LLM node 的作业使用 | 1, 14 | I108 |
| A249 | 文件系统的大小与可用空间（`akio_sys::fs::space`） | 已进入 akio 的 main 并锁定（自 `a8171fda` 起），LLM node 的磁盘信息使用 | 1, 14 | I108 |
| A256 | fit 的 TURN 角色设置的 akio-turn 静态设置：中继套接字绑定在端口范围内、nonce 的密钥来自服务器之间共享的 secret、流客户端的最大消息 | 已进入 akio 的 main 并锁定（自 `d8d51f61` 起，akio 的 ADR-186）：`TurnConfig::relay_ports`、`nonce_secret`、`max_stream_message` | 4, 11 | I111, I112 |
| A257 | akio-turn 供嵌入它的服务器使用的钩子：每个中继数据报的用户名、方向和大小，并能决定是否放行（用户名的带宽）；服务器的事件（分配、刷新、释放、拒绝、凭据失败）；某地址是否为其中继地址之一；其 permission、channel 和待定 allocation 的计数 | 已进入 akio 的 main 并锁定（自 `d8d51f61` 起，akio 的 ADR-186 更新 1）：`TurnConfig::on_relay`、`on_event`、`TurnServer::holds_relay`、`TurnStats` 的新计数 | 1, 11 | I111, I112 |
| A258 | 在运行中的 akio-turn 服务器上修改设置（凭据、配额、上限、生存期），以及排空：在已有 allocation 自然结束期间不再接受新的 allocation | 已进入 akio 的 main 并锁定（自 `d8d51f61` 起，akio 的 ADR-186 更新 2）：`TurnServer::set_limits`、`set_auth`、`drain` | 10, 11 | I111, I112 |
| A259 | `RtcServer` 上每个 peer 自己的配置（`accept_offer_with`）：一个会话的编解码器，如同 SFU 以其为每类媒体选定的编解码器应答发布者，并以同样的编解码器应答其观看者 | 已进入 akio 的 main 并锁定（自 `d8d51f61` 起，akio 的 ADR-187）：`RtcServer::accept_offer_with` | 12 | I113 |
| A260 | akio-webrtc 中供 SFU 使用的 RTP 转发：收到的包写到另一个 peer 的发送媒体行上，改写其 SSRC、负载类型、序号和时间戳，映射其头部扩展 | 已进入 akio 的 main 并锁定（自 `d8d51f61` 起，akio 的 ADR-187）：`Peer::write_rtp` | 13 | I113 |
| A261 | 接收方的码率上限以 REMB 告知远端发送方，以及按 peer 设置的 ICE consent 超时 | 已进入 akio 的 main 并锁定（自 `d8d51f61` 起，akio 的 ADR-187）：`Peer::set_receive_bitrate_cap`、`RtcConfig::set_ice_timeouts` | 10, 11 | I113 |
| A263 | akio-media 的 RTMP 服务器：按服务器设置的消息上限，按 fit 的方式告知拒绝（`NetStream.Publish.Unauthorized`、`NetStream.Play.Failed`、重试），订阅成功之后才发播放的状态，从接受连接到推流或播放的期限 | 已在 akio 的 main 并已固定（自 `575ab8fe` 起），akio 的 ADR-197；流媒体角色的 RTMP 监听器（akit-config、akit-media）使用它：读取 `max_message_bytes`（未给时为 8 MiB，与 fit 相同）并约束客户端的消息，`handshake_timeout` 也约束到第一次推流或播放的时间（`start_timeout`），拒绝带有 fit 的状态；作为尚不支持而拒绝的做法已移除。 | 4, 11, 19 | I122 |
| A264 | akio-media 的 RTSP 服务器：每个请求（其方法、URL、`Authorization` 和连接的会话）上的钩子，可以答复该请求；DESCRIBE 经过 hub 的播放钩子；为各轨道保留 URL 的查询参数（`Content-Base`），并接受写在轨道控制之前的查询参数（`.../cam?token=T/streamid=0`）；无会话连接的空闲期限 | 已在 akio 的 main 并已固定（自 `575ab8fe` 起），akio 的 ADR-197；流媒体角色的 RTSP 监听器（akit-config、akit-media）使用它：fit 的 `rtspauth.go` 移植到 `on_request` 上（Digest、Basic 或 URL 查询；检查 DESCRIBE、ANNOUNCE、SETUP、PLAY 和 RECORD，PLAY 和 RECORD 按会话的流检查）；读取 `auth_methods`、`realm` 和 `idle_timeout`；不带质询的 403 和作为尚不支持的拒绝已移除。 | 4, 19 | I122 |
| A265 | akio-media 的 SRT 服务器：把访问控制语法的 stream ID 中资源的查询参数（`#!::r=live/cam?token=T,m=publish`）与流的路径分开，与普通 stream ID 相同 | 已进入 akio 的 main 并已锁定（自 `575ab8fe` 起；akio `f363d3c4`，ADR-197）：`StreamId::parse` 把 `r=` 的查询参数拆入 `query`；akit 的临时方案（以 `BAD_REQUEST` 拒绝这样的 stream ID）已移除 | 19 | I122 |
| A266 | akio-media 的 `HttpFlv` 和 `Hls` 在路径前缀下工作，请求路径保持原样；一个 `Hls` 同时提供两种分片格式（`?format=`） | 已在 akio 的 main 并已固定（自 `575ab8fe` 起），akio 的 ADR-197；`httpflv` 和 `hls` 处理器（akit-media）使用它：akio-media 接收处理器的 `prefix`（`HttpFlvConfig::prefix`、`HlsConfig::prefix`），请求路径保持原样，一个 `Hls` 提供两种分段格式（`HlsConfig::formats`）；路径改写和第二个服务已移除。加密频道仍每种格式一个服务，因为密钥提供者不知道格式。 | 13, 19 | I123 |
| A267 | akio-media 的 WHEP：对没有推流者的流的 offer 保持到推流者出现（在等待期限内，且对保持的数量设上限），推流者离开时观众在等待期限内等下一个推流者 | 已在 akio 的 main 并已固定（自 `575ab8fe` 起），akio 的 ADR-197；流媒体角色的 WebRTC 端口（akit-media）使用它：WHEP 请求等待发布者 `streaming.webrtc.play_wait`（同时最多 1024 个），观众等待重新发布 10 秒，与 fib 相同；play_wait 不生效的警告已移除。 | 10, 11, 19 | I124 |
| A268 | 绑定在端口 0 的 UDP 监听器上的 `RtcServer`：其 host 候选取监听器实际绑定的端口 | 已在 akio 的 main 并已固定（自 `14866da8` 起），akio 的 ADR-192；streaming.webrtc（akit-media）和 webrtc.media（akit-webrtc）使用它，端口 0 的监听器把绑定到的端口给候选：探测套接字已移除 | 19 | I124 |
| A283 | 运行在调用者引擎上的 BitTorrent 客户端（fit 向 fib 提出的 A79） | 已在 akio 的 main 并已固定（自 `575ab8fe` 起），akio 的 ADR-196；客户端角色（akit-bittorrent）使用它：其客户端运行在监听器的引擎上（`ClientConfig::engine` 设为 `Host::engine`）：它自己的引擎已移除 | 16 | I152 |
| A284 | BitTorrent 客户端按地址拒绝 peer、限制其连接数和同时拨号数、在运行时修改其限制（fib 的 A77、A78） | 已在 akio 的 main 并已固定（自 `575ab8fe` 起），akio 的 ADR-196；客户端角色（akit-bittorrent）使用它：其 `access` 作为客户端的过滤器（`set_filter`，重载时 `refilter`），原地设置 `max_conns`、`max_half_open`、`disk_queue_bytes`、`max_conns_per_torrent` 和 `upload_slots`（`Client::set_limits`），种子或分类的 `max_conns` 和 `upload_slots`（`Torrent::set_limits`）：对它们的"尚不支持"拒绝和限制变化时建立新客户端的做法已移除 | 11 | I152, I154 |
| A285 | tracker 服务器的存储：所有 peer 的上限、原地修改上限和 TTL、列出并计数其种子（fib 的 A85） | 已在 akio 的 main 并已固定（自 `575ab8fe` 起），akio 的 ADR-196；tracker 角色（akit-bittorrent）使用它：读取 `max_peers`（`max_total_peers`），重载原地设置上限（`set_config`），统计和指标中有 `peers`，列出公开 tracker 的种子（`range`）：上限变化时新建存储和对 `max_peers` 的拒绝已移除；其 HTTP 和 UDP 仍为 akit 自己的实现（决定第 110 行） | 11 | I151 |
| A286 | 磁力链接的种子在其 info 到达后使用自己的存储目录（fib 的 `StorageOpener`） | 已在 akio 的 main 并已固定（自 `575ab8fe` 起），akio 的 ADR-196；客户端角色（akit-bittorrent）使用它：每个种子以 `AddOptions::dir`（其目录或其分类的目录）添加，磁力链接的存储在其 info 到达后在那里建立：元数据到达后移除并重新添加磁力链接种子的做法已移除 | — | I153 |
| A287 | 等待分片并优先请求它们的种子字节读取器，以及文件优先级 | 已在 akio 的 main 并已固定（自 `575ab8fe` 起），akio 的 ADR-196；客户端角色（akit-bittorrent）使用它：添加时和 Admin API 的 PATCH 中的文件优先级（fib 的 0 到 7，保存在 `torrents.json` 中，以 `set_file_priorities` 设置），种子在有了想要的分片后即完成：其 501 已移除；`bt_stream` 基于 `Torrent::reader` 读取（I155）；顺序下载和文件已有的字节数属于 A320 | 1 | I155 |
| A288 | 种子的 tracker 及其 announce、peer 来源和 web seed 的状态，以及原地重新校验（fib 的 A87、A88）；构建选定文件、可停止的构建器 | 已在 akio 的 main 并已固定（自 `575ab8fe` 起），akio 的 ADR-196；客户端角色（akit-bittorrent）使用它：`/bittorrent/torrents/{id}/trackers` 给出每个 tracker 的 announce、按来源的 peer 和 web seed 的状态，原地重新校验（`Torrent::recheck`），`whole_dir` 以遍历到的文件构建（`build_path_files`），构建随其条目停止（`stop_flag`）：未知状态、以重新添加做的重新校验、对有排除文件的目录的拒绝和运行到结束的构建均已移除 | — | I157, I156 |
| A277 | 客户端响应所在连接的对端证书链，以及能把被拒绝的证书留给调用方查看的客户端 TLS 校验 | 已在 akio 的 main 并已固定（自 `14866da8` 起），akio 的 ADR-193；集群管理端的传输（akit-cluster）使用它：每次调用保留其连接验证过的证书链，被拒绝的证书来自 `ClientError::Tls`；探测已移除 | 1, 15 | I132–I139c |
| A295 | akio-media 的 MP4 读取器：跳过样本表的探测，以及构建之前就知道表的大小 | 已在 akio 的 main 并已固定（自 `575ab8fe` 起），akio 的 ADR-197；媒体库的扫描（akit-media）使用它：用 `mp4::Prober` 探测文件，每个文件读取若干 KB，轨道的表在读取前由 `index_bytes_estimate` 估算大小，电影缓存据此接纳电影；为探测而整个读取 `moov` 的做法已移除。媒体数据被截断的文件会被列出，在提供时被拒绝，与 fit 相同。 | 4 | I141 |
| A296 | 处理器可在其引擎上设置的定时器 | 已在 akio 的 main 并已固定（自 `14866da8` 起），akio 的 ADR-195；akit-media 使用它：`vod` 和 media_tokens 撤销的挂起请求使用 `Suspended::deadline`，频道的挂钟使用 `akio::timer::after_send`；截止时间线程已移除 | 1, 4 | I142, I145, I146 |
| A297 | akio-media 的基于 TLS 的 RTMP 客户端（`rtmps://`） | 已在 akio 的 main 并已固定（自 `575ab8fe` 起），akio 的 ADR-197；流媒体角色的推送目标（akit-config、akit-media）使用它：接受 `rtmps://` URL（未给端口时为 443），通过 TLS 推送；作为尚不支持而拒绝的做法已移除。 | — | I146 |
| A298 | akio-media 的 RTMP 和 SRT 客户端在会话上线和结束时告诉其所有者，并给出其发送量 | 已在 akio 的 main 并已固定（自 `575ab8fe` 起），akio 的 ADR-197；流媒体角色的 RTMP 推送目标（akit-media）使用它：客户端进入的每个状态（`on_state`）推动推送，结束的客户端（包括因凭据被拒）按推送自己的退避重试，并计入其字节数（`stats`）；对流的监视和客户端自带的 `Reconnect` 已移除。SRT 目标保留自己的会话处理器，它本就能得知握手和关闭。 | 1 | I146 |
| A301 | `H2Client` 在引擎优雅关闭时结束其连接（`GOAWAY`；没有打开的流时立即关闭，否则在最后一个流结束后关闭），如同 HTTP/1 客户端关闭其空闲连接 | 已进入 akio 的 main 并锁定（自 `db34bfd7` 起）：`H2Acceptor::on_shutdown`；akit 的权宜做法（`EngineSlot::shutdown`）已去掉 | 4, 10 | I18, I18b |
| A302 | io_uring 上的 `Conn::close` 像 epoll 上一样重置一个收到了未交付数据的 TCP 连接（或提供以重置方式关闭的 `Conn::abort`）：目前进行中的接收在 shutdown 之后取走数据，面对零窗口的对端永远收不到重置 | 已进入 akio 的 main 并锁定（自 `5893a0ed` 起）：建议 (a)，akio 的 ADR-188（未交付输入时以 `SO_LINGER` 0 关闭；`akio_sys::reset_on_close`）；fastcgi.rs 的 `cut_connections` 在 io_uring 上通过 | — | I75 |
| A303 | 在工作窃取（ADR-104）下依然成立的联动背压：暂停的上游读取（akio-http 的 `ResponseBody::hold_reads`，akit 的 `Download::hold_reads` 在其上）与写满的下游（`BodyStream::queued_bytes`、`on_drain`）像在事件循环上一样限制流式转发占用的内存 | 已进入 akio 的 main 并锁定（自 `2575a253` 起）：原因不是背压，而是 akio-buf 的每线程缓存，现在每个线程每个大小类最多保留 256 KiB（akio 的 ADR-190）；akit 的权宜做法（`akit_runtime::scheduled`，决定 91）已去掉：akit 的监听器采用 akio 的默认调度 | 8, 11 | I16, I17, I18b |
| A305 | 普通（plain）WebSocket 的迟到队列（其处理器的批次打开期间其他线程发送的内容）计入 `WsSender::queued_bytes` 并由 `on_drain` 等待，以连接的 `max_queued_bytes` 而不是固定的 4 MiB 为上限，并且在批次结束时绝不静默丢弃 | 已进入 akio 的 main 并锁定（自 `2575a253` 起）：akio 的 ADR-189；`large_transfers_both_ways` 在负载下通过；加密的 WebSocket 在发送被拒时仍会结束 | 8, 9 | I103b |
| A306 | 由 `akio_http::Service` 回答在进程内构造的请求：用方法、路径、头字段和请求体构造请求来运行其处理器，其回答（或分离后的回答）交给回调 | 已在 akio 的 main 并已固定（自 `14866da8` 起），akio 的 ADR-194；成员的链接使用它（akit-cluster 的 `linkmember::local_api`、akit-admin 的 `Server::local_call`）：Admin API 在进程内应答链接的调用，转交线程池的 handler 运行在它自己的有界线程池上；回环一跳已移除 | 93 | I139b |
| A311 | akio-http 为 Go 的 `net/http` 命名的每个状态码给出原因短语：现在 412、428、422、410、416 等发出的是 `Unknown` | 已在 akio 主线并已固定（自 `659417fd` 起）：Go 的 `http.StatusText` 命名的每个状态码都有原因短语，如 `412 Precondition Failed` | — | I163 |
| A312 | akio-socks 的中继像 `akio::relay::Peer` 一样半关闭（ADR-191 第三阶段）：HTTP/1 CONNECT 的原始隧道（`RawHandler` 增加 `on_eof`）和 SOCKS 会话把一侧的流结束在已中继的数据之后作为 FIN 传给另一侧，另一侧的回复仍会送回 | 已在 akio 的 main 并已固定（自 `ddeac74c` 起），akio 的 ADR-191（"隧道把半关闭传下去"）：`RawHandler::on_eof`，akio-socks 的 CONNECT 隧道、SOCKS 会话和上游在 `ProxyConfig::half_close` / `Socks::half_close`（默认 `true`）下调用 `Relay::eof`；forward_proxy 的 CONNECT 和 SOCKS 监听器直接使用，`half_closed_client_gets_the_reply` 不再忽略 | 9 | I55, I52 |
| A320 | 种子的顺序下载，以及它已有的每个文件的字节数（fib 的 `SetSequential`、`File.BytesCompleted`） | 已在 akio 的 main 并已固定（自 `9b58364a` 起），akio 的 ADR-199；客户端角色使用它：添加和 PATCH 时的 `sequential`，保存在 `torrents.json` 中，501 已移除；每个文件的 `completed` 来自 `Torrent::file_progress` | 1 | I157 |
| A313 | 媒体中心告知流的名额已空出：流离开流表后调用的钩子，这样在没有发布者的路径上等待的播放者放弃时，被已满的媒体中心拒绝的发布可以再试 | 已在 akio 主线并已固定（自 `575ab8fe` 起，akio 的 ADR-198）：`HubConfig::on_stream_removed` | 1, 4 | I145 |
| A326 | akio-regex 读取 Go 的 RE2 语法中它尚不支持的部分：Unicode 类（`\p{Han}`、`\pL`、`\P{...}`）、方括号中的 POSIX 类（`[[:alpha:]]`）、`\Q...\E` 和八进制转义 | 已在 akio 的 main 并已固定（自 `2c175238` 起），akio 的 ADR-200：Go 的 Unicode 类（Unicode 16.0）、POSIX 类、`\Q...\E` 和八进制转义；含这些语法的 RSS 规则 `re:` 模式能够加载 | 19 | I159 |
| A327 | 在 `InstancePool` 的单个任务运行时停止它：`submit` 返回的句柄（或任务的预算在池的中断之外再接受一个中断），只中断这一次调用，就像关闭池会中断所有调用一样 | 已完成：已在 akio 的 main 并自 `fabefd7a` 起固定（代码 `bf36e27d`），akio 的 ADR-218：`InstancePool::submit`/`submit_to` 返回 `JobHandle`，其 `interrupt()` 只停止这一个任务，无论它正在运行（中断其预算）还是在等待（不运行即取出，`JobError::Interrupted`）；`SyncPool::run_many` 在管道停止时中断其调用，临时方案已移除 | 1, 10 | I172 |
| A328 | 在已建立的连接上开始 TLS 握手（STARTTLS），客户端一侧，服务端一侧若顺带可得也要：握手前明文交换的字节仍归调用方，握手后连接的处理器像在 `Tls::client` 下一样收发明文 | 已在 akio 的 main 上并已固定（自 `1174dbf2` 起，akio 的 ADR-201）：`akio_tls::BlockingTls` 是基于调用方阻塞传输的 TLS 客户端，以其备选方案满足本请求；`akit-sync-net` 的 `Io` 就是这一传输 | 1, 15, 21 | I179, I184, I190, I191, I203, I206 |
| A329 | 用 OAEP（SHA-1 和 SHA-256，MGF1 用同一散列）以从 SPKI DER 或 PEM 读出的公钥做 RSA 加密 | 已在 akio 的 main（自 `476a6c28` 起），akio 的 ADR-203：`rsa::PublicKey::encrypt_oaep(hash, msg, label)` 和 `max_oaep_len`、`rsa::PublicKey::from_pem`（`PUBLIC KEY` 或 `RSA PUBLIC KEY`）和 `from_spki_der`、`rsa::PrivateKey::decrypt_oaep`；已固定（自 `476a6c28` 起），由 akit-sync-mysql 的 `caching_sha2_password` 和 `sha256_password` 在无 TLS 时的完整认证使用 | 15, 21 | I179 |
| A330 | LZ4（帧格式和块格式、xxHash32）与 Snappy（原始格式和 xerial 的分帧）编解码：压缩，以及有界的解压 | 已在 akio 的 main 上并已固定（自 `0ef477b1` 起，固定在 `34b664c4`），akio 的 ADR-204：`akio_lz4::{compress_frame, decompress_frame, compress_block, decompress_block, compress_block_bound, xxh32}` 和 `akio_snappy::{compress, decompress, decompressed_len, compress_xerial, decompress_any}`，每个解码器在分配前按上限检查；Kafka 批次两者皆用（I191） | 7, 21 | I191, I204 |
| A331 | akio-crypto 中的 MD4（RFC 1320），用于 NTLM 的 NT 散列 | 已在 akio 的 main（自 `b59aedfa` 起），akio 的 ADR-202；已固定（自 `476a6c28` 起，与 A329 一起）；由 I206b 使用 | 21 | I206b |
| A332 | HTTP/1 客户端支持 `Expect: 100-continue`：带请求体和该请求头的请求先发请求头，在超时之内等待 `100 Continue`（或最终应答，此时请求结束、不发请求体），再发请求体，如同 Go 的 `Transport.ExpectContinueTimeout` 和 fib 的客户端 | 已在 akio 的 main（自 `915182c5` 起），akio 的 ADR-209：`ClientOptions::expect_continue_timeout` / `ClientRequest::expect_continue_timeout`；已固定（自 `6c62a356` 起，它也向分离的流式处理函数发送 `100`），由 doris 目标使用：Stream Load 至多等待 1 秒 `100 Continue`，请求体只发送一次，发往 BE；临时方案已移除 | 1、8、21 | I209 |
| A333 | 供网关处理器使用的 akio-webdav：带等待上限的有界线程池、`read_only`、`hide`、不列目录、XML 请求体、PROPFIND 应答和锁的上限、锁属于其用户、只提供 RFC 4918、`PUT` 回调、服务器之间共享状态、自建锁系统（对应 fib 的 A105-A109） | 已在 akio 的 main 并已固定（自 `d95e4294` 起；`78e11e30` 增加 `NewLock::new` 和 `Retry-After: 1`），akio 的 ADR-232；由 `webdav` 处理器使用 | 1、4、8、11、21 | I216-I221 |
| A314 | 设置和读取套接字的缓冲区大小（akio-sys）：安全地设置 `SO_SNDBUF` 和 `SO_RCVBUF`，让 akit 中对端停止读取的测试固定自己的套接字，而不依赖主机的 TCP 自动调整 | 已在 akio 主线并已固定（自 `a7ef6314` 起）：`akio_sys::set_buffer_sizes` 和 `akio_sys::buffer_sizes`；对端停滞的测试把自己的套接字固定为 64 KiB（`crates/akit-listener/tests/support/stall.rs`） | 14, 18 | — |

## A1 运行中引擎上的 TCP 监听器

**问题。** `EngineBuilder::listen` 在 `build` 之前添加 TCP 监听器；`Engine` 在运行时有 `bind_udp`，但 TCP 没有对应的
方法，也没有办法关闭一个监听器并排空它的连接。fit 每次重新加载配置和每次 Admin API 修改都会替换监听器（fib 的
`AddBinding`、`RemoveBinding`、`ShutdownBinding`）。

**证据。** `crates/akio/src/lib.rs`：`EngineBuilder::listen`、`Engine::bind_udp`、
`Engine::adopt_tcp`（为在别处接受的流提供服务）。

**建议的 API。** `Engine::add_listener(Listener) -> io::Result<ListenerId>`、
`Engine::remove_listener(id)`（停止接受）、`Engine::shutdown_listener(id, drain: Duration)`
（停止接受，排空期过后关闭它的连接），监听器的后端和加速选项与构建时相同。

**akit 的用法。** I22 和 I28 在每次替换时对比新旧监听器的差异。I22 已在 `a9a620ab` 上这样做
（`akit_listener::Listeners::reload`）：换入前 `add_listener`，换入后以关闭超时 `shutdown_listener`；之前用的
`adopt_tcp` 临时措施已去掉。UDP 监听器还不能移除（A22）。

## A2 每次握手异步选择证书

**问题。** `ServerConfigBuilder::sni_cert` 在构建配置时就固定了证书。自动 HTTPS 会在证书续期时替换它们，按需 TLS
必须在握手期间签发证书，而且不能阻塞 I/O 线程。

**建议的 API。** 服务端配置上的解析器 `fn resolve(&self, hello: &ClientHello, done:
CertDone)`，`done` 可以稍后从其他线程以证书或告警完成；握手等待期间不占用线程。缓存命中的证书走同步快速路径。

**akit 的用法。** 基于 `a9a620ab`（ADR-098）的 I30：每个 TLS 监听器的配置都用
`ServerConfig::builder_with_resolver` 构建，其解析器 `akit_runtime::ListenerCerts` 从当前图的 `akit_tls::Certs`
内联作答（fit 的选择方式：精确或通配符名字，再看客户端支持什么，依据 `ClientHelloInfo` 的签名方案和套件），因此重载或
`-watch-certs` 可以替换证书而不关闭监听器，任何证书中的通配符都可用（I09 的 `sni_cert` 权宜做法拒绝第一个之后的）。
I34 为按需接收的名字稍后完成 `CertDone`：名字被拒绝时在 ask 客户端的线程上，证书获取后在 ACME 工作线程上。

## A3 过滤已接受的连接

**问题。** fit 的允许和拒绝列表在接受时就拒绝客户端，早于任何 handler 或 TLS 工作（fib 的 `Binding.Filter`，fit
清单中的 A73 和 A74）。

**建议的 API。** `Listener::filter(Fn(&SocketAddr) -> bool)`，在 I/O 线程上于 acceptor 之前调用，附带被拒连接数的
计数器；可在运行时替换。

## A4 PROXY 协议

**问题。** 位于负载均衡器后面的四层和 HTTP 监听器从 PROXY 头中取得客户端地址；上游连接也可能需要发送 PROXY 头。

**建议的 API。** 一个监听器选项，在 acceptor 运行之前读取并检查 v1 或 v2 头（带超时和大小上限），并在 `Conn` 上
提供这些地址；一个拨号选项，用于写出 PROXY 头。

## A5 akio-mux 中的 SNI 路由

**问题。** `akio-mux` 有 `Rule::Tls`，它匹配任何 ClientHello。TLS 直通需要服务器名，要从可能跨越多次读取的
ClientHello 中读出，并且不终结 TLS。

**建议的 API。** `Rule::TlsSni(matcher)`，或者一个拿到解析出的 SNI 和 ALPN 的决策回调，沿用 `Mux` 已有的嗅探上限。

## A6 CSR 与 JWS

**问题。** akit 的 ACME 客户端需要为它的密钥生成 PKCS#10 CSR，以及 JWS 签名（ES256、RS256）。

**已完成**（akio ADR-107，在其分支上编号为 093）：`akio_x509::CsrParams::sign` 生成请求，`CertificateRequest` 解析并检查请求。JWS 不需要
新东西：`akio_crypto::pkey::PrivateKey::sign` 已经给出 JWS 所用原始格式的 ES256/384/512、EdDSA 和 RS256。

## A7 MP4 读取器

**问题。** fit 的媒体库不转码，直接从 MP4 文件切出 HLS 和 fMP4 分片（fib A64）。媒体库路线开始时需要。

## A8 TUN 设备

**问题。** fit 的 VPN 路线在引擎上运行 TUN 接口。等这条路线在 akit 中开始时需要，在 fit 之后。

## A9 限制在 TLS 1.2 的 TLS 服务端

**问题。** fit 的 `listeners[].tls.max_version` 接受 `1.2`，用于只卸载 TLS 1.2 的网卡（Go 的
`tls.Config.MaxVersion`）。akio-tls 的 `ServerConfigBuilder` 有 `tls13_only`，但只能用 `__tls12_only` 把服务端限制在
TLS 1.2，而它是隐藏的，标明只供测试和互通工具使用。

**证据。** `50a82315` 的 `crates/akio-tls/src/config.rs`：`ServerConfigBuilder::tls13_only`、
`ServerConfigBuilder::__tls12_only`（`#[doc(hidden)]`）。

**建议的 API。** `ServerConfigBuilder::max_version(TlsVersion)`（以及 `min_version`），或公开的
`tls12_only(bool)`；`ClientConfigBuilder` 上也一样。

**akit 的用法。** I09 读取 `max_version`，把 `1.2` 拒绝为尚不支持；有了这个 API，akit-tls 按监听器的 `tls` 设置它。

**已实现**（akio ADR-121）：`ServerConfigBuilder::tls12_only(bool)` 与 `ClientConfigBuilder::tls12_only(bool)`。
`max_version` 为 `1.2` 时 akit-tls 在监听器的 TCP 配置上设置它；HTTP/3 仍为 TLS 1.3。

## A10 关闭 HTTP 客户端的空闲连接

**状态。** 已进入 akio 的 main（`0fc8f3a7`，`Client::close_idle`）并锁定。

**问题。** 图退役时，它的上游连接池会排空并关闭（I14，决策 004）。最后一个请求完成后，akio-http 的 `Client`
保持的空闲连接也应当关闭，就像 fit 的连接池关闭 fib 的客户端那样。akio 的客户端无法关闭它们：它们只在
`ClientOptions::idle_timeout`（fit 默认 60s）之后、服务端关闭它们时或引擎关闭时才关闭；丢弃 `Client` 也关不掉，
因为每个空闲连接的 handler 都持有它的一个克隆。

**依据。** `50a82315` 的 `crates/akio-http/src/client.rs`：`Pool`（空闲连接）是 `Inner` 私有的；`ClientConn`
持有 `client: Option<Client>`；只有 `DialAcceptor::on_shutdown` 和空闲清扫会关闭空闲连接。

**建议的 API。** `Client::close_idle(&self)`：立即关闭所有空闲连接，并让正在使用的连接不再回到空闲池（各自在
响应收完后关闭），如同 Go 的 `Transport.CloseIdleConnections` 和引擎关闭时所做的。不阻塞。

**akit 的用法。** `Pool::close` 在连接池排空后调用它。在此之前，已关闭连接池的空闲连接最多保持到它的
`idle_timeout`（记录在 I14 的进度条目中）。

**再次遇到（I38）。** 频繁替换测试：每次修改上游的重载都会替换它的连接池，被替换连接池的空闲连接一直保持到
`idle_timeout`；每分钟数千次重载会留下数千个打开的上游连接（I38 像 fit 一样把未变上游的连接池交给下一个图共享，
只剩下改变了的上游）。

**已实现（I38）。** 在 akio 分支 `claude/a10-close-idle` 上，提交 `af959290`（基于 `e79cc740`），未推送、未合并：
`Client::close_idle` 立即关闭空闲连接，并设置客户端的 `shutting_down` 标志（引擎优雅关闭所用的那个），使收完响应的
连接关闭而不再回到空闲池；请求路径不变。由 `client` 的 `close_idle_closes_idle_connections_now` 测试（macOS，以及
gpu51 的 epoll 和 io_uring）。akio 的 main 有了它、akit 的 `rev` 移过去之后，akit 在 `Pool::close` 中调用它。

## A11 请求自己的 `Host` 字段

**问题。** 反向代理会把客户端的 `Host` 传给上游，除非配置要求改写（fit 的代理，I15）。akio-http 的 HTTP/1
客户端总是根据请求 URL 写 `Host`，并丢弃请求自带的 `Host` 字段。

**依据。** `50a82315` 的 `crates/akio-http/src/client.rs`，`Client::attempt`：请求头按 `parse_url` 得到的
`Host: {host_header}` 写出，名为 `host` 的请求字段被跳过。

**建议的 API。** `ClientRequest::headers` 中设置的 `Host` 字段取代从 URL 得到的那个（URL 仍决定连到哪里），
或者提供 `ClientRequest::host(name)` 设置方法。

**akit 的用法。** I15 的代理通过上游连接池发送客户端的 `Host`，或其参数设定的 `Host`。

**已完成（I15）。** 在 akio 分支 `claude/i15-proxy-699f18`，提交 `552fe283`，未合并：`ClientRequest::headers`
中的 `Host` 字段代替从 URL 得到的那个发出（连接的地址与 TLS 请求的名称仍由 URL 决定），重定向到同源时保留，
重定向到别的源时去掉。同时，为了 fit 的代理不发送客户端没有发送的 `User-Agent`：值为空的 `User-Agent` 字段表示
不发送，也不添加 akio 的默认值（`akio-http`），与 Go 的客户端一致。akio-http 的测试在 macOS 和 Linux（epoll 与
io_uring）上通过。akit 的 I15 用到这两点；相关测试在 akit 的固定版本移到含 A11 的 akio 提交之前保持忽略。

## A12 HTTP 客户端的连接超时作用于每次连接

**状态。** 已在 akio 分支 `claude/akit-open-requests` 上实现（`22e038cc`，akio 的 ADR-154）；akit 已使用，尚未移动锁定。`akio::dns::HappyEyeballs` 用 `Engine::dial_with` 和它的 `connect_timeout` 拨出每一次尝试，单个地址也不例外，所以 akio-http 的 `Client` 与 `H2Client` 对任意数目的地址都遵守各自的连接超时。akit 不再把引擎的 `connect_timeout` 设为各上游中最短的那个（akit-listener 的 `build`）；akit-listener 的 `upstreams` 测试中的 `connect_timeout` 检查单个地址的上游受自己的超时约束，无论比另一个上游的短还是长。

**问题。** fit 按每个上游的 `connect_timeout` 限制建立到上游的连接所用的时间。akio-http 的客户端通过
`ClientOptions::happy_eyeballs.connect_timeout` 接受这个值，但 Happy Eyeballs 竞速器只在一个名字解析出两个及以上
地址时才使用它：单个地址（IP 字面量、只有一条记录的名字），或竞速器忙不过来而改为依次拨号时，用 `Engine::dial`
拨号，受引擎的 `Config::connect_timeout` 限制。

**依据。** `50a82315` 的 `crates/akio/src/dns.rs`：`HappyEyeballs::dial` 对单个地址直接返回
`engine.dial(addrs[0], ...)`，`in_turn` 在 `Outcome::Busy` 时用 `engine.dial` 拨号。

**建议的 API。** `Engine::dial_timeout(addr, timeout, acceptor, on_error)`（或给 `dial` 加超时），由
`HappyEyeballs::dial` 用于每次尝试，使它的 `connect_timeout` 无论有几个地址都成立。

**akit 的用法。** 每个上游的连接池设置自己的超时。在此之前，`akit_listener::engine` 把引擎的
`connect_timeout` 设为各上游中最短的那个；各上游一致时即为各自的值（记录在 I14 的进度条目中）。

## A13 `Files` 服务调用者给出的路径

**问题。** fit 的 `static` handler 在根目录下查找去掉 `strip_prefix` 后的请求路径；akit 的监听器按请求的规范路径
（去掉点段，I11）路由，并把它存在 context 的 local 里，因为 akio 的请求目标无法改写。akio-http 的 `Files` 从路由参数
`path`（只有 akio 自己的 `Router` 会设置）或原样发送的请求目标读取路径，所以 akit 两者都无法交给它。

**依据。** `50a82315` 的 `crates/akio-http/src/files.rs`，`Files::relative`：先取 `ctx.param_raw("path")`，否则用
`ctx.path()`；`Context::set_params` 是 `pub(crate)`。

**建议的 API。** `Files::serve(&self, ctx: &mut Context, path: &str)`，即给定路径的 `Service::call`（路径仍由
`Files` 做百分号解码和检查），或者公开设置请求路由参数的方法。

**akit 的用法。** `static` handler 传入去掉 `strip_prefix` 的规范路径；在此之前 `strip_prefix` 被拒绝为尚不支持，
而带有 `..` 段但仍在根目录内的路径（`/x/../ok.txt`）——监听器按 `/ok.txt` 路由、fit 的整套服务会提供它——由 handler
答 400，与 fit 的 handler 单独时的回答相同。

**已完成**（akio ADR-100，已在 akio 的 main `a9a620ab`，已锁定）：A13 为 `Files::serve(ctx, path)`；A16 为
`Files::twins(&[&str])` 和按 q 值选择副本；A17 为 `Files::try_paths(&[&str])`，配合用于 fit 的 dotfiles 的
`Files::hide(f)`；A18 为 `Files::list_directories(max_entries)`，页面与 fit 的逐字节相同。akit 的 `static` handler
自 I13 起使用它们：它提供规范路径（因此 `/x/../ok.txt` 被提供，与 fit 的整套服务一样），`strip_prefix`、`precompressed`、
`try_files`、`browse` 和 `browse_max_entries` 已支持。

## A14 `Files` 像网关的静态文件 handler 那样应答

**问题。** fit 的 `static` handler（akit 移植它的测试，规则 19）对一些请求的回答与 `Files` 不同，而 `Files` 没有
相应的设置：

- 按顺序尝试的索引文件列表，或者没有（`index: []`）；`Files` 只接受一个名字；
- 不带结尾斜杠请求的目录被重定向（301，`Location` 加上斜杠并保留查询串），使相对链接能正确解析；`Files` 直接提供
  索引文件；
- 带结尾斜杠请求的文件（`/a.txt/`）答 404；`Files` 丢掉空段后提供它；
- （已随 A16 完成：`Files::twins`，akit 按 `precompressed` 设置）压缩副本只对配置列出的编码提供，也只有这时才加
  `Vary: Accept-Encoding`；
- 内容类型来自完整的表（Go 的 `mime.TypeByExtension`：`.xml` 是 `text/xml; charset=utf-8`，`.avif` 也有，Linux 上
  还有 `/etc/mime.types`）、配置的 `default_type`，否则从前 512 字节嗅探；`Files` 只有 22 个扩展名的固定表，其余都是
  `application/octet-stream`；
- 不允许读取的文件答 403；`Files` 对任何 `stat` 错误都答 404；
- 只提供普通文件：`Files` 会打开任何不是目录的东西，所以根目录下的 FIFO 会占住它磁盘池的一个线程，直到有写者出现
  （akit 的测试 `a_hung_disk_holds_no_io_thread` 正依赖于此）；
- 带 `:` 的名字和其他名字一样；`Files` 对它答 404；
- 错误响应体如 `"404 Not Found\n"`；`Files` 发送 `"Not Found"`（没有 `try_files` 候选找到路径时也是）；
- `strip_prefix` 之下的目录列表以请求的整个路径为标题（`Index of /assets/`，带 `../` 链接）；`Files::serve` 以给它的
  路径为标题（`Index of /`，没有 `../`）：与路径一起给出标题（或前缀）即可（I13）。

**依据。** `50a82315` 的 `crates/akio-http/src/files.rs`：`Inner::index: String`、`Files::relative`（过滤空段，
拒绝 `:`）、`Inner::serve_disk`（目录提供索引文件；`fs::metadata` 出错一律答 404）、`Inner::load_tracked`（总是
查找 `TWINS`）、`Cached::new`（总是加 `Vary`）、`Files::mime`、`Inner::read`（对任何非目录调用 `fs::read`）。

**建议的 API。** `Files` 的构建设置：`index_files(&[&str])`、`redirect_directories(bool)`、`twins(&[&str])`
（编码及其顺序；为空则不再查找）、`mime(fn(&Path) -> Option<&'static str>)` 或一张表、`default_type(&str)` 和
`sniff(bool)`；以及固定行为：`PermissionDenied` 答 403，既不是普通文件也不是目录的答 404，带结尾斜杠的文件答 404，
允许 `:`，并用 `error_body(fn(u16) -> Response)` 生成简短的错误响应。

**akit 的用法。** `static` handler 按 fit 的参数（`index`、`precompressed`、`default_type`）和 fit 的固定行为设置它们；
在此之前，这些差异记录在 I12 的进度条目中，它的测试检查 akit 目前的回答并注明本请求，多于或少于一个名字的 `index`
列表和 `default_type` 被拒绝为尚不支持。

**已完成**（akio ADR-124，在 akio 的分支 `claude/a57-a58-a14-a15-a92` 的 `7d1b1670`，尚未合并，
已锁定）：`Files::index_files`、`redirect_directories`、`mime_types`（`MimeTypes::system`，Go 的表加系统的
`mime.types`）、`default_type`、`sniff`（Go 的 `DetectContentType`）、`error_response` 与
`serve_prefixed`；不可读的文件回 403，不是普通文件的（从不打开）以及带尾斜杠请求的文件回 404，允许 `:`。
akit 的 `static` handler 接受 fit 的 `index` 列表与 `default_type`，像 fit 一样重定向，回答 fit 的简短正文，
并以完整路径为 `strip_prefix` 之下的目录列表命名。

## A15 `Files` 的内存有界，磁盘池有超时

**问题。** fit 在内存中最多保存 `max_cache_bytes`（默认 64 MiB）的文件，在文件池中等待超过池超时的请求答 503，
因此不会无限等待卡住的磁盘（规则 4）。`Files` 限制它保存的每个文件的大小（`max_cached_bytes`）和较大文件打开的
句柄数（`max_open_files`），但不限制总量：根目录下每个不超过该大小的文件最终都可能进入内存；而在它磁盘池（16 个
线程、4096 个排队）中排队的请求会一直等到磁盘返回。

**依据。** `50a82315` 的 `crates/akio-http/src/files.rs`：`shards` 映射随每个读入的文件增长
（`Inner::load_tracked`）；`disk_pool()` 是 `max_threads` 16、`queue_capacity` 4096 的 `Pool`，`try_execute` 只在
队列满时拒绝。

**建议的 API。** `Files::max_cache_bytes(n)`（内存中的条目，与打开的句柄一样按最近最少使用淘汰），以及
`Files::disk_timeout(d)`：在 `d` 内未从磁盘池得到回答的请求答 503 并带 `Retry-After`，它的任务之后运行时不再回答。

**akit 的用法。** `static` handler 设置 fit 的 `max_cache_bytes`（及其默认值）和池超时；在此之前
`max_cache_bytes` 被拒绝为尚不支持，`Files` 占用的内存只受根目录下不超过 `max_file_bytes` 的文件总量限制（记录在
I12 的进度条目中）。

**已完成**（akio ADR-124，分支 `claude/a57-a58-a14-a15-a92` 的 `7d1b1670`，已锁定）：
`Files::max_cache_bytes`（默认 64 MiB，计入孪生文件与压缩副本，CLOCK 淘汰）与 `Files::disk_timeout`
（超时回 503 并带 `Retry-After`）。akit 的 `static` handler 接受 fit 的 `max_cache_bytes`，在文件池上最多
等待 fit 的 10 秒。

## A16 在配置的编码中按 q 值选择压缩副本

**问题。** fit 的 `static` handler 只为 `precompressed` 列出的编码提供文件的 `.br`、`.zst` 或 `.gz` 副本，并按客户端
`Accept-Encoding` 的 q 值（RFC 9110 第 12.5.3 节）选它最偏好的一个，相同时取列表中靠前的；`q=0` 的编码被拒绝，`*`
代表字段未列出的编码，编码名不区分大小写。`Files` 取它固定顺序 `br`、`zstd`、`gzip` 中第一个出现在字段里的，不看
q 值：`br;q=0` 得到客户端拒绝的 `br` 副本；`br;q=0.5, gzip` 得到 `br`；`*` 得不到任何副本；`GZIP` 和
`gzip ;q=1`（参数前有空白）也得不到。

**依据。** `50a82315` 的 `crates/akio-http/src/files.rs`：`pick` 按 `,` 切分字段，再把
`tok.trim().split(';').next()` 与 `TWINS` 的名字比较，区分大小写，不去掉名字后的空白，也不读 `q`；`TWINS` 固定为
`[("br", "br"), ("zstd", "zst"), ("gzip", "gz")]`。akit 的测试 `precompressed`
（`crates/akit-handler/tests/static_files.rs`）检查这些应答。

**建议的 API。** 配合 A14 的 `twins(&[&str])`（编码按相同 q 值时的偏好排列；为空时不查找副本也不加 `Vary`），
`pick` 按 q 值（编码自身的，否则 `*` 的，0 表示拒绝）不区分大小写地给磁盘上的副本排序，以配置的顺序打破平局，
没有 q 值大于 0 的副本时提供原文件。

**akit 的用法。** `static` handler 传入 `precompressed` 的列表。在此之前 akit 接受 `precompressed`，`Files` 按上述
方式提供它找到的副本；差异记录在 I13 的进度条目中，测试在每一处注明本请求。

## A17 依次尝试候选路径（`try_files`）

**问题。** fit 的 `try_files` 提供列表中第一个存在的路径：`{path}` 代表请求的路径，以 `/` 结尾的路径表示由索引文件
（或目录列表，A18）提供的目录；都不存在时答 404，此时不重定向不带斜杠的目录。`["{path}", "{path}/", "/index.html"]`
用来提供单页应用。带 `..` 段的候选，或 `dotfiles` `deny` 隐藏的点文件候选，被跳过。`Files` 只提供请求给出的路径，
它的 404 就是最终应答：akit 无法问它某个路径是否存在，也无法让它提供另一个路径（A13），除非在 I/O 线程上做
`Files` 在它的池中做的磁盘工作。

**依据。** `50a82315` 的 `crates/akio-http/src/files.rs`：`Service::call` 从 `Files::relative`（路由参数 `path`
或请求目标）取路径，`Inner::serve_disk` 找不到时自己答 404；没有接受路径或把未命中告诉调用者的方法。

**建议的 API。** `Files::try_paths(&[&str])`：带 `{path}` 占位符的候选模板，在磁盘池上依次解析（与路径一样连同解析
结果缓存），提供第一个是文件或有索引文件的目录的候选；不安全的候选（`..`、NUL、`\`），或被钩子拒绝的候选
（`hide(fn(&str) -> bool)`，用于 fit 的 dotfiles），被跳过；都没有时答 404。或者更通用的：配合 A13 的 `serve` 的
`Files::serve_first(ctx, &[PathBuf])`。

**akit 的用法。** `static` handler 传入 `try_files` 和它的点文件检查。在此之前 akit 像 fit 一样检查 `try_files`
（每一项以 `/` 或 `{path}` 开头；`dotfiles` 为 `deny` 时不指向点文件），然后拒绝为尚不支持，并注明 A13 和本请求。

## A18 为没有索引文件的目录生成列表

**问题。** fit 的 `browse` 为带尾部斜杠请求、没有索引文件的目录生成列表：一个 HTML 页面（`Index of /files/`，除根
目录外有 `../` 链接，目录在前，再按名字排序，每个名字做 HTML 转义，`href` 是相对的、百分号转义的单个段，大小和
UTC 修改时间），最多读取 `browse_max_entries` 项（默认 10000；还有更多时在最后一段说明），以点开头的名字无论
`dotfiles` 怎么设都不列出，`Content-Type: text/html; charset=utf-8` 和 `Cache-Control: no-cache`，每次都在文件池上
读取。`Files` 对没有索引文件的目录在它的磁盘池上答 404，akit 既无法把这个 404 与其它 404 区分，也无法在那里列出
目录。

**依据。** `50a82315` 的 `crates/akio-http/src/files.rs`：`fs::metadata(dir/index)` 失败或不是文件时，
`Inner::serve_disk` 返回 `Response::text(404, "Not Found")`。

**建议的 API。** `Files::list_directories(max_entries)`（默认关闭），在磁盘池上按上述方式应答，排序前先限制条目数
（规则 4 和 11）；或者一个钩子 `on_directory(fn(&Path, &Request) -> Response)`，对没有索引文件的目录在磁盘池上
运行，由调用者生成页面。

**akit 的用法。** `static` handler 为 `browse` 和 `browse_max_entries` 打开它。在此之前 `browse` 为 `true` 时被拒绝
为尚不支持并注明本请求；`browse` 为 `false`（fit 的默认值）和 `browse_max_entries` 被接受。

## A19 请求体边产生边发送的 HTTP 客户端请求

**问题。** 反向代理把客户端的请求体边到达边发给上游（规则 5），从不整体缓冲，并在上游跟不上时停止从客户端读取
（规则 8）。akio-http 的 HTTP/1 客户端只接受完整的请求体：代理必须先把每个上传整体保存在内存中，每个请求最多
`limits.max_body_bytes`（默认 16 MiB），上游才能看到第一个字节。

**依据。** `50a82315` 的 `crates/akio-http/src/client.rs`：`ClientRequest::body` 是 `Vec<u8>`；`Client::request`
把头和整个请求体编码进一个缓冲区（`Pending::bytes`），`ClientConn::begin` 用一次 `send_owned` 发出。没有分块的请求体，
也无法得知连接的写队列已排空。（客户端之下的 akio-core 已有所需的东西：`Conn::on_drain` 和写高水位，`conn.rs`。）

**建议的 API。** 请求体是一个流，而不是字节：

- `ClientRequest::streamed(len: Option<u64>)`（或 `ClientBody::Stream { len }`）：请求体稍后写入，已知 `len` 时用
  `Content-Length` 分帧，否则分块。
- `Client::request_streamed(req, on_ready, done)`：头写出后（连接建立后、等到池中的连接后、复用的连接已失效而重试
  后；请求体一旦开始发送，流式请求就不再重试，Go 的客户端也不重试这种请求），在连接的 I/O 线程上调用
  `on_ready(RequestBody)`。`RequestBody` 是 `Send` 的，提供 `write(&[u8]) -> Result<(), Closed>`（复制进连接的队列，
  分块时加上分块帧）、`queued_bytes()`、`on_drain(f)`（队列降到低水位以下时在 I/O 线程上运行 `f`）、`finish()`
  （最后一块，或检查已写满 `len` 字节）和 `finish_with_trailers(Headers)`；未完成就丢弃它会关闭连接，请求以
  `ClientError::Closed` 失败。`done` 和现在一样得到响应，有了 A20 则得到响应头。
- 响应可能在请求体完成前就开始或整个到达（上游提前答 413）：此时 `done` 运行，之后的写入失败。

**akit 的用法。** I16 的代理以流的方式接收客户端的请求体（`BodyMode::Stream`、`on_body`），把每块写进上游的
`RequestBody`，在 `queued_bytes` 高于水位时暂停读取客户端（A21），并在 `on_drain` 中恢复。上游连接池
（`akit-upstream`，它封装 `Client::request`）、I17 的取消（丢弃请求体）、I18 的 h2 上游（`H2Client` 上的同样接口）、
I49（WebSocket）和 I75（FastCGI）也会用到。akio 在 `60547435` 中实现了它（ADR-101：`ClientRequest::streamed`、
`RequestBody`，其 `on_drain` 以连接队列排空为准）；I16 通过 `akit_upstream::Pool::stream` 按上面的方式使用。

## A20 边到达边交付的 HTTP 客户端响应

**问题。** 反向代理把上游的响应边到达边发回，并在客户端跟不上时停止读取上游（规则 5 和 8）。akio-http 的客户端把
每个响应体整体缓冲（不超过 `ClientOptions::max_body_bytes`，默认 64 MiB），然后只回调一次：经过代理的下载整个
保存在内存中，超过 64 MiB 的响应失败，慢客户端也无法让上游慢下来。

**依据。** `50a82315` 的 `crates/akio-http/src/client.rs`：`ClientConn` 把每个响应体字节追加到
`ClientResponse::body`（`RState::Body`、`RState::Chunked`、`RState::UntilClose`），在 `complete` 中调用回调；从不
暂停连接的读取。

**建议的 API。** `Client::request_with(req, handler: impl ResponseHandler)`（`H2Client` 上也一样）：

- `on_head(&mut self, head: ResponseHead, body: ResponseBody)`：响应头到达后得到状态码、原因短语和字段（之前的
  1xx 临时响应照旧跳过或交付）；`ResponseBody` 是 `Send` 的，提供 `hold_reads(bool)`（停止和恢复读取连接，h2 则是该
  流的流量控制窗口）和 `cancel()`（关闭连接，或重置流）。
- `on_data(&mut self, chunk: &[u8])`：读到的每一段响应体，已去掉分块帧，只在本次调用内有效（规则 6）。
- `on_end(&mut self, trailers: &Headers)` 和 `on_error(&mut self, e: ClientError)`；另有两次读取之间的超时（fit 的
  `response_idle_timeout`，I17）。
- 这种响应不受 `ClientOptions::max_body_bytes` 限制，由 handler 决定。
- `on_end` 之后连接回到 keep-alive 池，和现在回调之后一样。

**akit 的用法。** I16 的代理在 `on_head` 中开始客户端的响应（`Detached::stream_response`），把每块写进它的
`BodyStream`，在客户端的 `queued_bytes` 高于水位时调用 `hold_reads(true)`，在客户端排空时（A21）调用
`hold_reads(false)`。I17（trailer、空闲超时、取消）、I18（h2 上游）和缓存（I67，响应经过时存储）也会用到。akio 在
`60547435` 中实现了它（ADR-101：`Client::request_with`、`ResponseHandler`、`ResponseBody`；`H2Client` 上还没有，
读取之间的空闲超时也还没有，分别随 I18 和 I17 而来）；I16 按上面的方式使用。

## A21 可暂停其客户端读取、并在客户端排空时得到通知的服务端请求

**问题。** 联动背压（规则 8）的另一半是被代理请求的客户端一侧：上游跟不上时停止读取客户端的请求体；客户端跟不上
响应时，在它赶上时得到通知，以便恢复上游。akio-http 的服务端把流式请求体按客户端发送的速度交给 `on_body`，流式响应
（`BodyStream`）只能轮询（`queued_bytes`）；上下文和流都接触不到连接的 `hold_reads` 和 `on_drain`。

**依据。** `50a82315` 的 `crates/akio-http/src/context.rs`：`Context` 和 `Detached` 无法访问连接；`BodyStream` 只有
`write`、`queued_bytes` 和 `finish`。`crates/akio-http/src/session.rs` 的 `State::Stream`：每次读到的数据立即交给
sink。`crates/akio-http/src/h2.rs` 的 `on_data`：无论 sink 是否跟得上，DATA 一到就补充流的接收窗口（“请求体被
立即消费”）。akio-core 在每个连接上两半都有（`ConnInner::hold_reads`、`ConnInner::on_drain`，
`crates/akio-core/src/conn.rs`），升级后的连接用的 `akio_http::raw` 也有。

**建议的 API。**

- `Context::body_reads() -> BodyReads`（用于 `BodyMode::Stream`；`Send`，`detach` 后由 handler 保存）：`hold(bool)`。
  在 HTTP/1 上暂停连接的读取（因而也暂停其后流水线中的请求，这是必须的）；在 h2 和 h3 上停止补充该流的流量控制
  窗口，其他流照常进行。
- `BodyStream::on_drain(f)`：响应排队的字节降到低水位以下时（已经低于则立即）或连接关闭时，在连接的 I/O 线程上
  运行 `f`；在 h2 和 h3 上，是流的发送窗口和连接的队列允许继续写入时。
- 流式传输中请求体超过限制：akio 已允许 handler 提前应答或丢弃 `Detached`（关闭连接），无需更多。

**akit 的用法。** I16 的代理在上游 `RequestBody::queued_bytes`（A19）高于水位时暂停读取客户端的请求体，并在它的
`on_drain` 中恢复；在客户端 `BodyStream::queued_bytes` 高于水位时暂停读取上游（A20），并在
`BodyStream::on_drain` 中恢复。压缩（I47）和 FastCGI（I75）也会用到。akio 在 `60547435` 中实现了它（ADR-101：
`Context::body_reads`、`BodyReads::hold`、`BodyStream::on_drain`，HTTP/1.1、HTTP/2 和 HTTP/3 都有）；I16 按上面的
方式使用。

## A22 移除运行中引擎的 UDP 监听器

**状态。** 已在 akio 分支 `claude/akit-open-requests` 上实现（`22bc4402`，akio 的 ADR-155）；akit 已使用，尚未移动锁定。`Engine::remove_listener` 与 `Engine::shutdown_listener` 接受按对端区分的 UDP 监听器（新对端被丢弃，已有对端被排空，到期关闭），`UdpBinding::shutdown` 排空运行时绑定的套接字，akio-h3 向正在排空的监听器上的连接发送 `GOAWAY`。akit-listener 的重载像对待 TCP 监听器一样移除和修改服务 `h3` 或 `udp` 的监听器：拒绝（`ReloadError::Udp`）已去掉；引擎自己的 UDP 监听器用 `shutdown_listener` 排空，重载绑定的用 `UdpBinding::shutdown` 排空。在原地址上被替换的 UDP 监听器最多排空 `UDP_REPLACED_DRAIN`（2 秒），因为这期间内核散列到它的套接字上的新对端得不到应答；没有替代者的被移除监听器排空整个排空超时。测试：akit-listener 的 `h3` 中的 `reload_knows_h3_listeners` 与 `reload_drains_h3`（移除启动时的 h3 监听器，以及在原地址上替换它；进行中的请求得到应答），以及其 `l4` 中的 `udp_listener_removed`。

**问题。** A1 能在运行时添加、移除和排空 TCP 监听器；交给 builder 的 UDP 监听器不能移除
（`Engine::remove_listener` 返回 `Unsupported`）。akit 在这样的监听器上提供 HTTP/3，所以移除或修改 akit 启动时就服务
`h3` 的监听器的重载（或 Admin API 修改）在重启之前都被拒绝。运行时新增的 HTTP/3 用 `Engine::bind_udp`，其
`UdpBinding::close` 立即关闭所有连接，不排空。

**证据。** `crates/akio/src/lib.rs`（`a9a620ab`）：`Engine::unlisten` 拒绝 `Kind::Tcp` 以外的一切；
`Engine::add_listener` 拒绝 UDP（运行时用 `bind_udp` 绑定 UDP）；`crates/akio-core/src/group.rs` 的
`UdpBinding::close`。

**建议的 API。** `Engine::remove_listener` 和 `Engine::shutdown_listener(id, drain)` 也支持 UDP 监听器（按对端的
UDP：不再接收新对端，对已有的调用 `on_shutdown`，到期关闭剩下的），`Engine::add_listener` 也接受 UDP 监听器；或者
含义相同的 `UdpBinding::shutdown(drain)`。

**akit 的用法。** `akit_listener::Listeners::reload`（I22、I28）像移除 TCP 一侧那样移除并排空监听器的 HTTP/3，
`ReloadError::Udp` 的拒绝随之去掉。

## A23 Unix 域流式监听器

**问题。** `admin.address` 为 `unix/<path>` 时，fit 的 Admin API 监听 Unix 套接字（权限设为 0600，替换残留的
套接字文件，拒绝仍在使用的），这样只有属主的进程能访问，无需端口和令牌。akio 的监听器只接受 `SocketAddr`：TCP 或 UDP。
在 akio 支持之前，akit 把 `unix/` 地址作为尚不支持拒绝。

**证据。** `crates/akio/src/lib.rs`（`a9a620ab`）：`Listener::tcp(SocketAddr)`、
`Listener::tcp_from_std(std::net::TcpListener)`、`Listener::udp(SocketAddr)`；没有 Unix 域监听器，
`Conn::peer_addr` 是 `SocketAddr`。

**建议的 API。** `Listener::unix(path)`（以及 `Listener::unix_from_std(UnixListener)`），服务同样的 acceptor
（akio-http 的 `serve`），其连接的对端地址为占位值或枚举；监听前设置套接字文件的权限（`Listener::mode(0o600)`），
残留文件由调用方或某个选项删除。支持 epoll、kqueue 和 io_uring。

**akit 的用法。** `admin.address` 为 `unix/<path>` 时，`akit_admin::Server::start` 在该路径上监听，与 fit 的
`admin.Start` 一样；那里不检查 Host，与 fit 一样。文件提供者的控制套接字（I29）也可能用到。

**已实现**（akio ADR-121）：`Listener::unix(path)`、`Listener::unix_from_std(UnixListener)` 与
`Listener::unix_mode(mode)`（在 `listen` 之前设置），支持 epoll、kqueue 和 io_uring；残留的套接字文件被替换，
正在使用的或不是套接字的文件返回 `AddrInUse`；地址为 `UNIX_ADDR`；文件留给调用方处理。akit 的 Admin API 在此
监听（0600），关闭时删除该文件。

## A24 关闭连接的 HTTP/1 响应

**状态。** 已在 akio 分支 `claude/akit-open-requests` 上实现（`22bc4402`，akio 的 ADR-157）；akit 已使用，尚未移动锁定。带 `Connection: close` 的 HTTP/1 响应无论从哪条路径发出，发送后都会关闭连接、暂停读取（不再读取被拒绝的请求体），也不再处理排在它后面的流水线请求。Admin API 的 401（`guard`）和 `read_body` 的 413 都带 `Connection: close`，与 fit 相同；`body_limit` 对流式请求体的 413 也是如此。测试：akit-admin 的 `token`（排在 401 后面的流水线请求不被处理）与 `loads_refused`（413 之后关闭连接，不再读取其余请求体），以及 akit-middleware 的 `body_limit_closes_http1`。

**问题。** 服务在读完请求体之前拒绝请求（流式读取中发现请求体超限而回 413，或流式路由上 `Content-Length` 已经超限），
无法在回答后关闭连接：akio-http 只根据请求决定是否保持连接，继续读取请求体的剩余部分（交给没人读的 sink 或丢弃），
并保留连接等待下一个请求。服务设置的 `Connection: close` 会被发出，但不生效。fit 的 Admin API 会关闭这样的连接
（Go 的 `MaxBytesReader`），客户端无法让服务器读取它已拒绝的无限长请求体；在 akio-http 下唯一的限制是请求体超时，
发送快的客户端永远触发不了。

**证据。** `crates/akio-http/src/session.rs`（`a9a620ab`）：`keep_alive` 来自请求的 `Connection` 和版本；
`State::Stream` 在响应之后仍继续交付数据块；`crates/akio-http/src/message.rs` 的 `Response::encode` 原样写出服务的
`Connection` 字段，`Responder::send` 只在 `!keep_alive` 时关闭连接。

**建议的 API。** 响应带 `Connection: close` 时生效（发送后关闭，并停止读取请求体），或提供
`Context::close_after_response()` / `Detached::close_after(..)`；对流式请求体，提供让 sink 停止交付的方法
（`ctx.stop_body()`），之后响应发出即关闭连接。

**akit 的用法。** Admin API 对超过 `max_config_bytes` 的加载回 413（I26）后关闭连接，与 fit 一样；
对没有令牌的请求回 401（I27）后也关闭连接，让客户端不能在一个连接上反复尝试令牌；I41 在数据面上的
大小限制同样如此。

## A29 不分配内存的应答钩子

**状态。** 已在 akio 分支 `claude/akit-open-requests` 上实现（`8caab91c`，akio 的 ADR-158）；akit 已使用，尚未移动锁定。`akio_http::ResponseObserver`、`HttpAcceptor::observer`、`Context::set_observed` 与 `akio_h3::serve_with_observer`。akit-listener 的 `Dispatcher::track` 让监听器的观察者凭两个字（图的 ID；指标槽位、路由下标和是否记日志）写访问日志行并计数，不分配内存。被追踪的请求（其 span 的 ID 放不进两个字）和路由可能改写目标的记日志请求（`rewrite`、`wasm`：`Middleware::changes_target`；日志行写的是监听器分派时的目标）仍用应答过滤器。认证出的 `user` 仍不记入日志：两个字装不下名字。

**问题。** 访问日志（I21）和指标（I37）要在发送应答的线程上得知每个应答，不论是哪个线程（代理的请求在上游
完成后才应答）。唯一的办法是 `Context::add_response_filter`，它把闭包装箱：带着任何东西（开始时间、指标槽、
日志分片）的闭包每个请求都要分配一次内存，而规则 13 要求热路径避免这样。fit 的分发器也用钩子计数，但 Go 的闭包
不比交给它的 `OnFinish` 多花什么。akit 已经在处理器返回后读 `Context::status`，不用钩子就能统计在处理器返回前
应答的请求（fit 的 inline 处理器、`respond`、404）；分离的应答（代理、在池上读取的静态文件）没有别的办法。

**证据。** `crates/akio-http/src/context.rs`（`a9a620ab`）：`add_response_filter` 执行
`self.fin.filters.push(Box::new(f))`；`Finish::filters` 内联保存两个，但每个都是 `Box<dyn FnOnce>`。akio-http
自己的 `HttpMetrics::middleware`（`observe.rs`）也这样分配，并且每个请求克隆一次 `Arc`。

**建议的 API。** 每个服务一个观察者，在构建监听器时设一次，请求在其 `Finish` 中内联携带几个字：

```rust
pub trait ResponseObserver: Send + Sync + 'static {
    /// 应答正在发送（在发送它的线程上），带着请求设下的字。
    fn on_response(&self, resp: &Response, req: &Request, words: [u64; 2], started: Instant);
}
akio_http::serve_with(cfg, svc).observer(Arc<dyn ResponseObserver>);
ctx.set_observed(words: [u64; 2]); // 不分配；此时记下 started
```

分离的上下文保留这些字，在其应答发送时调用同一个观察者。

**akit 的用法。** `akit_listener::Dispatcher` 把路由的指标槽和日志分片的序号设为这些字，其观察者写访问日志行
并统计请求：每个请求既不分配内存，也不碰引用计数。装箱的过滤器（`Dispatcher::track`）随之去掉；I64 的追踪也用
同一个钩子。

## A30 监听器接受的打开连接数

**状态。** 已在 akio 分支 `claude/akit-open-requests` 上实现（`57a942af`）；akit 已使用，尚未移动锁定。`Telemetry::open_accepted`（及 `Metrics::open_accepted`）：akit-listener 的抓取据此写 `akit_connections_open`（fit 的 `fit_connections_open`），只计接受的连接。

**问题。** fit 的 `fit_connections_open` 统计监听器上打开的客户端连接。akio 的 `Telemetry::open_connections`
统计所有打开的连接，包括引擎拨出的（akit 在监听器的引擎上拨出的上游连接池连接）和 UDP 对端，所以 akit 的这个
指标会多出它的上游连接；而按循环的计数（`accepted`、`dialed`、`closed`）也不区分关闭的连接属于哪一种。

**证据。** `crates/akio-core/src/telemetry.rs`（`a9a620ab`）：`conn_opened(limited)` 对每种连接都加到同一个
`open` 计数（`akio-epoll/src/reactor.rs` 和 `akio-uring/src/reactor.rs` 对拨出的连接以 `limited` 为 false 调用
它）；`conn_closed` 不分种类地减去。

**建议的 API。** `Telemetry::open_accepted()`（或 `LoopCounters` 中按循环的 `accepted_open` 指标）：现在打开的
已接受 TCP 连接，不含拨出的连接和 UDP 对端。

**akit 的用法。** `akit_listener::metrics::Scrape` 把它写作 `akit_connections_open`（fit 的 `fit_connections_open`），替代 `open_connections`。

## A32 正则表达式在哪里匹配、它的分组，以及替换

**问题。** fit 的 `rewrite` 中间件替换路径中正则表达式的每一处匹配（`regexp` 和 `replacement`，用 `$1` 和
`${name}` 表示分组），`redirect` 中间件用一次匹配的分组构造 URL（`"to": "/new/$1"`）。akio-regex 只回答模式是否
出现在文本中：既不找出位置，也不捕获分组。akit 以“暂不支持”拒绝这些字段（I40）。

**证据。** `crates/akio-regex/src/lib.rs`（`a9a620ab`）：`Regex` 只有 `is_match`、`is_match_fmt` 和
`nfa_is_match`；crate 文档说分组会被解析，但“不捕获任何内容”。Pike VM（`crates/akio-regex/src/exec.rs`）
不为线程保存位置。

**建议的 API。** 在 `Regex` 上，采用 Go 的 `regexp` 和 `regex` crate 的最左优先语义，像现在一样线性时间（带捕获槽的
Pike VM，或先用 DFA 找出匹配的结束和开始，再只为这次匹配计算槽）：

- `find_at(&self, text: &str, start: usize) -> Option<Range<usize>>` 和 `find_iter`；
- `captures(&self, text: &str) -> Option<Captures>`（每个分组的范围，按序号和名字）；`group_names`；
- `expand(&self, caps: &Captures, template: &str, text: &str, out: &mut String)`，模板规则与 Go 的
  `Regexp.Expand` 相同（`$1`、`${1}`、`$name`、`${name}`、`$$`；未知或未匹配的分组为空；格式不对的 `$` 是它自己），
  以及与 Go 的 `ReplaceAllString` 相同的 `replace_all(&self, text, template) -> Cow<str>`，包括空匹配。

**akit 的用法。** `rewrite` 的 `regexp` 和 `replacement`（在解码后的路径上 `replace_all`），以及 `redirect` 在
`to` 中引用的分组（在转义路径上 `captures`，再 `expand`），都在编译配置时准备好；akit-config 中“暂不支持”的拒绝
随之去掉。

**状态。** 已由 I48 在 akio 中实现（ADR-115，`26c500b5`）：按建议提供 `find`、`find_at`、`find_iter`、`captures`、
`expand` 和 `replace_all`，匹配与分组采用 Go 的最左优先语义（重复按 Go 的形状编译），在 132 000 个随机用例上与
Go 的 `regexp` 核对一致。

## A33 被中间件修改的请求：字段和请求目标

**问题。** 中间件在 handler 看到请求之前修改它：fit 的 `headers` 中间件设置、添加和删除请求字段，`rewrite`
中间件修改路径，之后的中间件（ForwardAuth 复制的字段、JWT 的 claims 字段）也会修改。akio-http 的 `Context`
只以共享引用提供请求（`req()`），字段和请求目标都不能修改。

**证据。** `crates/akio-http/src/context.rs`（`a9a620ab`）：`Context` 把请求放在私有的 `ReqCell` 中（在
`Detached` 或升级共享它之前归 `Context` 所有），只提供 `req(&self) -> &Request`、`path`、`header` 和 `local`；
没有 `&mut` 访问。`Request` 的 `headers` 和 `target` 是公有字段。

**建议的 API。** `Context::req_mut(&mut self) -> Option<&mut Request>`，请求被共享之后（`detach` 或升级之后）
返回 `None`；或者更窄的 `Context::request_headers_mut` 和 `Context::set_target(&mut self, target: &str)`。之后
akio 读取请求的地方（`Files` 的条件请求和范围请求字段、`path()`、路由器的参数）都能看到修改。

**akit 的用法。** `headers` 中间件在调用 handler 之前就地修改请求字段，`rewrite` 中间件修改请求目标；临时方案
随之去掉：保存在上下文 local 中的请求字段（`akit_runtime::REQUEST_FIELDS`，由 `request_headers` 读取），以及
保存在 `CANONICAL_PATH` 中的重写后路径（它只留给 I11 的规范化路径，或者也去掉）。在此之前，修改后的字段只到达
`proxy` handler 的上游（记录在 I40 的进度条目中）。

**已完成**（akio ADR-126，分支 `claude/a33-a48` 的 `2afb267b`，已锁定）：`Context::req_mut() ->
Option<&mut Request>`，请求被共享（`detach`、升级）之后返回 `None`；路由参数仍读取它们匹配时的路径；挂起的请求恢复时
带着完整的请求，可以修改。akit 的 `headers`、`basic_auth`、客户端证书、ForwardAuth 和 JWT 中间件以及缓存都就地修改
请求字段（`akit_runtime::set_request_headers` 替换它们）；`rewrite` 修改请求目标（`set_request_path`），akit-listener
把请求目标的路径规范化，于是 `REQUEST_FIELDS`、`request_headers` 和 `CANONICAL_PATH` 都去掉了：handler 读取
`ctx.req()` 和 `ctx.path()`。访问日志写的是 listener 留下的请求目标（fit 的 `RequestURI`，它的 `rewrite` 不改动它），
只为记录日志的请求复制一份。
I71 的 `wasm` 中间件在从插件的池恢复的请求上，通过它设置插件修改过的请求字段。

## A35 按长度分帧的流式 HTTP/1.1 响应

**状态。** 已在 akio 分支 `claude/akit-open-requests` 上实现（`22bc4402`，akio 的 ADR-157）；akit 已使用，尚未移动锁定。`stream_response` 按响应头给出的 `Content-Length` 为 HTTP/1.1 响应体分帧：不足该长度的响应体会关闭连接，超出长度的写入被拒绝，流式编码或响应体过滤器会去掉该长度并改用分块。代理在所有版本上都保留上游给出的长度（但在 HTTP/1.1 上带尾部字段的响应仍分块发送，只有分块才能携带尾部字段），FastCGI 处理器也保留应用给出的长度（不是数字的长度会被去掉）。测试：akit-proxy 的 `stream` 中的 `stream_download` 与 `broken_download`（按长度分帧；不足长度时被截断并关闭连接）。

**问题。** 流式转发长度已知的上游响应时，代理应像 fit 那样带着这个长度发出：客户端由此知道还有多少（下载进度、范围的
结尾），并能从分帧上分辨被截断的响应体和完整的响应体。akio-http 的服务端在 keep-alive 连接上把每个流式 HTTP/1.1 响应
（`stream_response`）都按 chunked 发送；随它给出的 `Content-Length` 字段会和 `Transfer-Encoding: chunked` 一起发出，
这是无效的，所以 akit 去掉了它。HTTP/2 和 HTTP/3 保留该字段，它们的 DATA 帧本身就足以分帧。

**证据。** `crates/akio-http/src/context.rs`（`60547435`）：只要 HTTP/1 响应是 keep-alive 的 1.1，`start_stream`
就设置 `Transfer-Encoding: chunked`，不看它的头部；`BodyStream::write` 把每块按 chunk 分帧。`message.rs` 的
`Response::encode` 不给流式响应加 `Content-Length`，但保留给定的。

**建议的 API。** `stream_response` 在 HTTP/1 上尊重给定头部中的 `Content-Length`：不用 chunked 分帧，各块原样写出，
`finish` 检查长度是否写满（没写满时关闭连接，被截断的响应体就该如此），超出长度的写入被拒绝。如果从头部读字段太隐晦，
也可以是含义相同的 `Context::stream_response_sized(status, headers, len: u64)`。

**akit 的用法。** I16 的代理把长度已知、超过 64 KiB 的响应流式发给 HTTP/1.1 客户端时带上它的 `Content-Length`（现在
按 chunked 发送，去掉该字段：记录在 I16 的进度条目中）。缓存（I67）在边读边提供已存储的响应时也会用到。

## A45 公开的定时器

**状态。** 已在 akio 分支 `claude/akit-open-requests` 上实现（`22e038cc`，akio 的 ADR-154）；akit 已使用，尚未移动锁定。`akio::timer::after_send` 与 `SendTimer::cancel`，akio 的一个有上限的定时器线程。akit 自己的定时器线程（`akit_upstream::timer`）已删除：探测、h2 连接池的空闲清扫、缓存的锁与磁盘超时、JWK 集的获取、FastCGI 的清扫、WebSocket 隧道的空闲超时、四层服务的开场超时、清扫与排空以及 sockmap 的排空都改用 akio 的，并在等待的事已无意义时取消定时器（探测已有结果、连接已被接走、获取已结束、磁盘读取已完成）。

**问题。** 主动健康检查（I35）每个 interval 探测上游的每个地址一次，TCP 探测还必须在超时到达时判为失败：需要有东西在
一段延迟之后运行回调。akio 有定时器，但在锁定的提交上没有一个是公开的：I/O 循环的时间轮（`akio-timer`）是内部的，
akio-http 的定时器线程（`crate::timer::after`，用来设置其客户端的请求超时）是 `pub(crate)`。网关还有更多用处：ACME 的
续期和重试（I31）、带退避的重试（I54）、控制面上的任何周期任务，否则每一处都要各自启动一个线程。

**证据。** `60547435` 上：`crates/akio-http/src/timer.rs`（`pub(crate) fn after`）；`crates/akio-timer`（"akio
internals ... (use `akio`)"），没有任何地方重新导出。akio 的 `claude/akio-all` 分支有一个 `akio_core::timer::after(delay, f)`，
挂在调用它的 I/O 线程的时间轮上，不在 main 上。

**建议的 API。** `akio::timer::after(delay, f: impl FnOnce() + Send + 'static) -> TimerHandle`：延迟过后在定时器线程
（或某个引擎的 I/O 线程）上运行 `f`，从不阻塞它；以及 `TimerHandle::cancel`。绑定引擎的形式 `Engine::after` 会在引擎的
某个 I/O 线程上运行 `f`，并在引擎停止时丢弃它。和 akio 的一切一样有界：待运行定时器有上限，超过时返回错误。

**akit 的用法。** `akit_upstream::timer` 是临时方案：akit 自己的一个线程，持有一个待运行任务的堆，上限 65,536（每个被
探测的地址最多有两个待运行任务：它的下一次探测和当前探测的超时）。有了这个 API 就替换它，探测的超时也改为取消，而不是
留着运行。

## A48 获知请求的结束：响应已完整发出，或客户端已离开

**问题。** fit 的 `concurrency_limit` 把请求计为进行中，直到它的响应发出或客户端离开，用的是 fib 的 `OnFinish` 和
`OnCancel`。akio-http 两者都不告诉服务：请求上唯一的钩子是响应过滤器（`Context::add_response_filter`），在响应头发出时
运行。流式响应（`stream_response`，akit 的代理对超过 64 KiB 的响应体都用它）在响应体之前就运行它，于是请求在响应体
还在发送时就离开了限制；而客户端在请求以 detach 方式等待时（上游很慢）离开，请求在处理器放开 `Detached` 之前什么也
听不到，于是它的名额一直占着，直到上游回答或超时。过滤器的闭包还是装箱的，每个请求一次分配（A29 已记录）。

**证据。** `crates/akio-http/src/context.rs`（`60547435`）：`Finish::apply` 在 `Out::send` 和 `start_stream` 中、
即发送响应头时运行过滤器；`BodyStream::finish` 和它的析构不运行请求的任何东西；`Detached` 和 `BodyStream` 在被使用之前
无从得知连接或流已关闭（`BodyStream::write` 只在写入时返回错误）。

**建议的 API。** `Context::on_end(f: impl FnOnce(End) + Send)`，在请求结束时运行一次：响应完整写出后（流式响应的最后一个
字节交给连接）为 `End::Sent`，连接或流先关闭时为 `End::Gone`，无论请求是在应答中、已 detach 还是都不是。接受几个字而
不是装箱闭包的形式（如 A29 的观察者）可以不经过分配器。`Detached::on_gone(f)`（或可轮询的 `is_gone()`）让等待中的
处理器在客户端离开时放弃上游的工作。

**akit 的用法。** `concurrency_limit` 在 `on_end` 时归还请求的名额，与 fit 的 `OnFinish`/`OnCancel` 一样；现在它在响应头
发出时，或请求未回答就被丢弃时归还（I41 进度条目中记录的临时方案）。代理（I17）在 `Gone` 时取消上游请求；访问日志
（I21）和指标（I37）可以把流式响应的耗时算到它结束。

**已完成**（akio ADR-127，分支 `claude/a33-a48` 的 `2afb267b`，已锁定）：`Context::on_end(f) -> bool`、
`Detached::on_end(f)` 和 `End { Sent, Gone }`，每个钩子恰好运行一次（响应完整交给连接后为 `Sent`，流式响应在完成时；
客户端先离开时为 `Gone`，请求等待或流式发送时都能得知，或者响应被放弃）；`on_gone` 与它们并存。`concurrency_limit`
在 `on_end` 时归还名额。代理已经在 `on_gone` 时取消上游请求（A38）。仍未完成：访问日志、指标和 span 把流式响应的耗时
算到响应头，大小写的是它的 `Content-Length`；fit 在 `OnFinish` 时写出它们，带着已写出的字节数，而 `End` 不带这个数
（body tap 可以计数，但每个流式响应都要付出代价）：留作后续。

## A49 由中间件限制请求体大小

**状态。** 已在 akio 分支 `claude/akit-open-requests` 上实现（`22bc4402`，akio 的 ADR-157）；akit 已使用，尚未移动锁定。`Context::limit_body` 为读取请求体的任何一方限制请求体。超过限制时，流式请求体的 sink 收到新增的 `BodyEvent::TooLarge` 后被丢弃，请求以 413 应答，除非处理器已经拿走了响应。`BodyEvent` 新增变体是 akio 的破坏性变更（该枚举是穷尽的）：akit 的每个 sink 都匹配了它（代理、WebSocket 隧道、FastCGI 处理器、Admin API 和测试中的 sink）。akit-listener 用 `limit_body(max_body_bytes)` 限制每个流式请求体，但 CONNECT 的除外（隧道或扩展 CONNECT 的流不是请求体）；`body_limit` 对每个请求调用 `limit_body(max_bytes)`，在此之前由自己用 fit 的措辞应答声明长度超限或缓冲后超限的请求体（akio 自己的 413 写的是 "Payload Too Large"）；代理和 FastCGI 处理器收到 `TooLarge` 后应答 413，若响应已开始则截断响应，并放弃上游请求。akit-runtime 的局部值 `MAX_BODY_BYTES`（处理器曾据此限制流式请求体）已去掉。测试：akit-middleware 的 `body_limit`、`body_limit_streamed`、`body_limit_h2`（h2c：低于、等于和超过限制，声明长度和逐渐增长，发给缓冲请求体的处理器和代理）与 `body_limit_closes_http1`；akit-handler 的 `streamed_body_limit`（FastCGI 处理器，HTTP/1.1 和 h2c）。

**问题。** fit 的 `body_limit`（fib 的 `Context.LimitBody`）为读取请求体的任何处理器限制请求体：流式请求体超过限制时，
在处理器的 `OnBody` 中以 `ErrBodyTooLarge` 失败并回 413，HTTP/1 连接关闭而不是继续读剩下的部分。在 akio-http 中，只有
监听器的 `HttpConfig::max_body_bytes` 限制缓冲的请求体；流式请求体（`BodyMode::Stream`）不受限制地交给处理器的 sink，
中间件看不到也无法包装这个 sink（`Context::on_body` 会替换它；sink 是私有的）。

**证据。** `crates/akio-http/src/context.rs`（`60547435`）：`on_body` 保存一个 sink，`deliver` 是 crate 私有的；
`crates/akio-http/src/session.rs`：`max_body_bytes` 的检查只作用于缓冲的请求体及其声明的长度。

**建议的 API。** `Context::limit_body(&mut self, max: u64)`，可在处理器设置 sink 之前或之后调用，降低本请求的上限：
超过后 akio-http 以错误事件（`BodyEvent::TooLarge`，或与 `Chunk`、`End` 并列的 `Err`）结束交付，除非响应已经开始，
否则回 413，并在 HTTP/1 上于回答发出后关闭连接而不是继续读（配合 A24）；HTTP/2 和 HTTP/3 重置该流。

**akit 的用法。** `body_limit` 对每个请求调用它，去掉临时方案：没有声明长度的流式请求体只由读取 akit-runtime 的
`MAX_BODY_BYTES` 本地值的处理器（代理）限制，中间件会调低该值；缓冲的请求体在全部到达后检查（I41 进度条目中记录的
临时方案）。监听器自己对流式请求体的 `max_body_bytes` 也改用它。

## A36 HTTP 客户端请求的响应头超时和空闲超时

**问题。** fit 用三种方式限制一次上游交换（它的 `response_header_timeout`、`response_idle_timeout` 和
`response_timeout`）：上游开始响应最多可用多久（超过则 504），响应体中途最多可静默多久（超过则截断响应），以及整个
交换。akio 的 HTTP/1 客户端只有最后一种（`ClientRequest::timeout`，对 `request_with` 计到 `on_end` 为止）：代理无法
对迟迟不开始响应的上游回答 504 而又让长下载继续，也无法在整整一小时到期前切断中途停滞的上游。akit 在 I/O 线程上没有
自己的定时器可用（akio 的定时器是内部的），而 akit 自己的定时器线程还需要在响应头到来前取消请求，akio 同样做不到
（A37）。

**证据。** `crates/akio-http/src/client.rs`（`60547435`）：`ClientRequest` 只有 `timeout`；`ClientError::Timeout`
是唯一的超时错误。ADR-101 写明流式响应“没有空闲间隔超时”。

**建议的 API。** `ClientRequest::header_timeout(d)`：从请求头写出（流式请求体可能仍在发送）到响应头到达；超过则请求以
`ClientError::Timeout`（或 `HeaderTimeout` 类）失败并关闭其连接。`ClientRequest::idle_timeout(d)`：两次读取响应体
之间的最长间隔；超过则以同样的错误调用 `on_error` 并关闭连接。两者都适用于 `request`、`request_with` 和
`request_streamed`，`H2Client` 也一样（I18）。响应体被挂起（`ResponseBody::hold_reads`）的时间不算空闲：是客户端自己
选择停止读取。

**akit 的用法。** I17b：上游的 `response_header_timeout` 和 `response_idle_timeout`（fit 的默认值 60s）设到每个
被代理的请求上；响应头超时回答 504，空闲超时像中途断开那样截断响应（对 HTTP/2 和 HTTP/3 上未声明长度的响应体，用
I17 的 `Akit-Error`（fit 的 `Fit-Error`）尾部字段结束）。

## A37 可在任意时刻取消的 HTTP 客户端请求

**问题。** 客户端离开时，代理放弃它的上游请求（fit 的 `OnCancel`）。akio 的客户端在响应头到来后可以放弃响应
（`ResponseBody::cancel`），流式请求可以通过丢弃未完成的 `RequestBody` 放弃；但请求体整体发出的请求（大多数请求）在
响应头到来前没有句柄：`Client::request` 和 `request_with` 什么也不返回。上游还在处理时离开的客户端，会让上游继续工作，
并占着 akit 的一条连接和一个 `max_conns` 名额，直到上游回答或 `response_timeout` 到期（默认 1h）。

**证据。** `crates/akio-http/src/client.rs`（`60547435`）：`request`、`request_with` 和 `request_streamed` 返回
`()`；`ResponseBody::cancel` 随 `on_head` 才到。

**建议的 API。** `request_with`（和 `request`）返回 `RequestHandle`（`Clone + Send`），带 `cancel()`：请求发出前
取消则直接丢弃；发出后则关闭其连接（HTTP/2 上重置其流）；处理器收到一次 `on_error(ClientError::Cancelled)`，除非它已
收到 `on_end` 或 `on_error`。从别的线程取消时投递到连接的 I/O 线程，和 `ResponseBody::cancel` 一样。

**akit 的用法。** I17b：代理把句柄和它的应答放在一起，在客户端离开时取消（A38）；I45 的重试用它取消放弃的那次尝试。

## A38 能得知客户端离开的分离服务端请求；可在运行时修改的写停滞超时

**问题。** 服务端的两个缺口，都与离开或停下的客户端有关：

1. 分离的请求（`Context::detach`）在写之前得不到客户端离开的任何消息：等待上游响应头的代理无法为已离开的客户端取消
   上游请求（A37）。更糟的是，在 HTTP/1 上，请求体流式到达（`BodyMode::Stream`）的请求在连接关闭时仍保留其请求体
   接收器：HTTP/1 会话把请求的上下文（也就包括接收器）放在它的状态里，而只要分离的应答还握着连接，会话就一直存在，
   所以接收器既没有得到通知，也没有被丢弃。HTTP/2 会丢弃已关闭连接的流以及它们的接收器，akit 的代理（I17）正是靠这个
   取消 h2 或 h3 客户端的上传；中途离开的 HTTP/1 上传客户端要到交换结束才会被察觉。
2. fit 的 `write_stall_timeout`（30s）：响应等待客户端取走已发送内容的最长时间。akio 的 `Config::write_timeout`
   正是这个界限（有输出排队而一字节也写不出），但它属于整个引擎，构建时固定（`Live` 能改 `idle_timeout` 等，不能改它）：
   akit 无法在重载时应用配置的值。

**证据。** `crates/akio-http/src/session.rs`（`60547435`）：`Session::on_close` 保留 `State::Stream { ctx, .. }`
不动；`h2.rs` 的 `on_close` 会清空流。`context.rs`：`Detached` 只有 `respond` 和 `stream_response`。`akio-core` 的
`telemetry::Live` 没有 `set_write_timeout`。由 akit 的 `failure.rs` 中客户端中途离开上传的测试发现（I17）。

**建议的 API。** (1) `Detached::on_gone(f)`（分离前为 `Context::on_gone`）：请求的连接关闭、或其流在响应完成前被
重置时，`f` 在连接的 I/O 线程上运行一次；如果已经发生则立即运行。HTTP/1 会话在连接关闭时丢弃流式请求的接收器（或以
`BodyEvent::Aborted` 结束它），和 HTTP/2 一样。(2) `Live::set_write_timeout(Option<Duration>)`，与 `idle_timeout`
相同。

**akit 的用法。** I17b：代理注册 `on_gone` 来取消上游请求（A37），且不把它计为上游的失败，补上 fit 的
`TestClientAbort` 中“响应头之前”和 HTTP/1“上传中途”两种情况；`limits.write_stall_timeout` 在启动和重载时设置引擎的
写超时。I49 的 WebSocket 和隧道转发也用同样的方式得知客户端离开。

## A54 空闲的 HTTP/1 连接在宽限期后排空，而非立即关闭

**状态。** 已在 akio 分支 `claude/akit-open-requests` 上实现（`8caab91c`）；akit 已使用，尚未移动锁定。`HttpConfig::idle_drain_grace`（默认 250 ms；fit 没有这个选项，akit 用默认值）。akit 的重载测试（`crates/akit/tests/reload.rs`）不再把在排空中的监听器的空闲连接上发出的请求算作重试：客户端的任何错误都算失败。

**问题。** 监听器排空时（`Engine::shutdown_listener`、`Engine::shutdown`），akio-http 立即关闭空闲的 HTTP/1
keep-alive 连接。客户端可能已经在这条连接上发出了下一个请求，或者正在发：请求遇到关闭而得不到应答，客户端看到的是
重置或文件结束。HTTP/1 无法告诉空闲的客户端它的连接要关了（HTTP/2 有 `GOAWAY`），所以关闭本身与线路上每个在途请求
竞争。akit 排空重载移除或改变的监听器（I22、I28），所以此刻正在用被移除或被替换的监听器的客户端，除非重发请求（HTTP
客户端对幂等请求可以这样做，RFC 9112 第 9.3.1 节），就会看到一个失败的请求。

**证据。** `crates/akio-http/src/session.rs`（`afbbb521`）：`on_shutdown` 运行 `Session::shutdown`，其 HTTP/1
路径是 `h1_shutdown`；响应顺序中没有响应时，`reserve_response` 立即交出一个槽位，`fill_close` 关闭连接。akit 的
`crates/akit/tests/reload.rs`（I22）统计其客户端在这种关闭后重发的请求（每次替换每个客户端至多一个），因为不重发就会
失败。

**建议的 API。** 排空时给空闲的 HTTP/1 连接一个宽限期：空闲连接最多保持打开这么久，期间到达的请求以
`Connection: close` 应答，响应后关闭连接；期间没有请求到达则在宽限期结束时关闭。期间收到部分请求的连接视为忙碌。
宽限期不超过排空的截止时间：`ServerConfig::idle_drain_grace(Duration)`（默认几百毫秒，0 为现在的行为），或
`shutdown_listener` 的一个参数。排空开始时已在套接字接收缓冲区里的请求无论如何都会被读取并应答。

**akit 的用法。** `akit_listener::Listeners::reload` 以 `-shutdown-timeout` 排空移除和改变的监听器时用它；
`akit/tests/reload.rs` 中的重发去掉，其客户端把每个错误都计为失败。它把竞争缩小到只在宽限期之后才发下一个请求的客户端，
只有空闲了那么久的客户端才会这样。

## A51 `H2Client` 的流式请求：重置、超时、trailer、`GOAWAY`

**问题。** 到 h2 上游的代理以流的方式转发每个交换（`H2Client::open`），和 HTTP/1 一样
（`Client::request_with`，A19、A20）。HTTP/1 路径具备、h2 路径缺少的有四点：

1. **无法重置。** `open` 返回的 `H2Upload` 只有 `write` 和 `finish`：客户端已离开时，代理无法重置上游的流
   （`RST_STREAM CANCEL`）。`H2Conn::cancel` 存在，但只有整体请求的超时能用到它。
2. **没有超时。** 只有 `request` 会启用 `ClientRequest::timeout`；`open` 忽略它。
3. **没有请求 trailer。** `H2Upload` 无法用结尾的 HEADERS 帧结束请求体，因此请求的 trailer（包括 gRPC 的，I50）
   无法到达 h2 上游。
4. **遇到 `GOAWAY` 时被遗忘。** `GOAWAY` 判定不再处理的流（高于其最后流 id）会被移除并让其回调失败，但流式请求的
   `on_event` 不会收到通知：它会永远等待。而且在 `GOAWAY` 之后客户端仍报告 `is_open`，而每个新流都以 `Closed` 失败。

**证据。** akio `afbbb521` 的 `crates/akio-http/src/h2client.rs`：`open` 返回 `H2Upload { write, finish }`；
只有 `request` 为超时调用 `crate::timer::after`；`H2Conn::cancel` 是私有的；`handle` 的 `GOAWAY` 分支调用
`s.cb.take()`，从不调用 `s.events`；`is_open` 就是 `conn.is_open()`。由 I18 经 h2c 的代理发现
（`crates/akit-upstream/src/h2.rs`）。

**建议的 API。** `H2Upload::cancel()`（或 `open` 同时返回的句柄上的同名方法）：以 `CANCEL` 重置该流，
`on_event` 收到一次 `H2Event::Error(ClientError::Cancelled)`，除非它已结束。`open` 像 `request` 一样启用
`req.timeout`：超时后重置并报 `Error(Timeout)`。`H2Upload::finish_with_trailers(Headers)`。遇到 `GOAWAY` 时，
不再处理的流式请求收到 `Error(Closed)`（若有 `Refused` 类别，调用方便知道可以换处重试），且收到 `GOAWAY` 后
`H2Client::is_open`（或新的 `accepts_streams`）为 false。

**akit 的用法。** I18b：`akit_upstream::h2` 去掉它的权宜之计：放弃的流（客户端离开、超时、客户端太慢）被重置，
而不是任其运行、让其连接停收新流并在其他流结束后关闭；用来执行 `response_timeout` 的按地址定时检查不再需要；
请求 trailer 会发往上游；`GOAWAY` 让其不再处理的流失败（502，或 I45 的重试）并让该连接停收新流。I50 的 gRPC
代理四点都需要。

**已完成**（akio ADR-110，已在 akio 的 main `f6750e93`，I18b 已锁定）：`H2Upload::stream()` 给出
`H2Stream`，其 `cancel` 重置该流（`H2Upload::cancel` 亦然）；`open` 启用 `ClientRequest::timeout`；
`H2Upload::finish_with_trailers`；`GOAWAY` 判定不处理的流以及其后的请求以新增的 `ClientError::Refused`
失败，收到 `GOAWAY` 后 `is_open` 为 false。I18b 四项都已使用。

## A52 `H2Client` 按流的背压

**问题。** 规则 8 要求背压联动：慢客户端暂停上游的读取，慢上游暂停客户端的读取。在 HTTP/1 上，akio 的
`ResponseBody::hold_reads` 和 `RequestBody::queued_bytes` / `on_drain` 做到了这一点（A19、A20）。akio 的 h2
客户端两者都没有：

1. DATA 一到就把每个流的接收窗口还回去（每帧都 `window_update`），所以无论消费方如何，服务器都以连接允许的
   最快速度发送流式响应。客户端较慢的代理只能缓冲它，或放弃这个流。
2. `H2Upload::write` 无界排队且不报告任何信息：字节在流的 `upload` 队列中等待窗口打开，生产方无从得知有多少。

**证据。** akio `afbbb521` 的 `crates/akio-http/src/h2client.rs`：`handle` 的 `DATA` 分支对每个不结束流的帧调用
`window_update(&mut out, sid, total)`；`H2Upload::write` 推入 `UpShared::q`，`pump` 再把它移入
`CStream::upload`（一个 `VecDeque<u8>`），外部没有任何计数。

**建议的 API。** 在 `open` 建立的流上：`hold_reads(bool)`：暂停期间不归还该流的窗口（已在途的 DATA 仍会到达，
至多一个窗口）；恢复时立即归还已消费的部分。可选 `consume(n)`，供边转交字节边归还窗口的调用方使用。在
`H2Upload` 上：`queued_bytes()`（已接受、尚未放入 DATA 帧的字节）和 `on_drain(f)`（降到 0 时调用一次，或立即调用），
并且超过 `max_queued_bytes` 时 `write` 失败，与 `RequestBody` 一致。

**akit 的用法。** I18b：代理的转发在客户端落后时暂停 h2 下载，并按队列控制上传节奏，与 HTTP/1 完全相同；akit 的
权宜之计（暂停的下载超过 `HELD_LIMIT`（4 MiB）后被切断，上传队列可增长到请求体上限）不再需要。

**已完成**（akio ADR-110，`f6750e93`）：`H2Stream::hold_reads` 在暂停期间不归还流的窗口；
`H2Upload::try_write`、`queued_bytes` 和 `on_drain`，受 `H2Options::max_queued_bytes` 限制。未做：
`consume(n)`。I18b 用它们暂停下载、为上传控制节奏，与 HTTP/1.1 一样。

## A53 `H2Client` 的连接：服务器的流数上限、连接超时、ALPN 回退

**问题。** h2 连接池在有空闲流的连接上开流，没有时再拨一个新连接：它必须知道服务器允许多少个流。它还要按上游的
`connect_timeout` 限制连接时间，并且对 fit 的 `h2`，在服务器未通过 ALPN 选择 h2 时回退到 HTTP/1.1。

1. akio 的客户端忽略 `SETTINGS_MAX_CONCURRENT_STREAMS`（设置 3），也不报告它：超出的请求会被服务器拒绝
   （`REFUSED_STREAM`）。akit 假定为 100，即 RFC 9113 允许服务器公布的最小值。
2. `H2Client::connect` 用 `HappyEyeballs::default()` 竞速各地址，调用方无法设置其 `connect_timeout`；`dial` 使用
   引擎的超时（与 HTTP/1 客户端的 A12 相同）。
3. 在 TLS 上，无论 ALPN 选了什么，`dial` 都说 h2；选择 `http/1.1` 的服务器会失败。

**证据。** akio `afbbb521` 的 `crates/akio-http/src/h2client.rs`：`handle` 的 `SETTINGS` 分支匹配 1、4、5 和 8，不含 3；
`connect` 构造 `akio::dns::HappyEyeballs::default()`；`dial` 传入 TLS acceptor，不查看协商出的协议。

**建议的 API。** `H2Client::max_concurrent_streams()`（服务器最新的值，收到其 SETTINGS 之前为 `u32::MAX`）和
`open_streams()`；超出上限的请求由调用方选择在客户端中（有界地）等待，或立即以 `Busy` 失败。
`H2Client::connect_with(engine, host, port, tls, opts, HappyEyeballs, ready)`。经 TLS 拨号时报告 ALPN 选择的协议
（`ready` 收到 `enum { H2(H2Client), Http1(Conn) }`），或在不是 `h2` 时以明确的错误失败。

**akit 的用法。** I18b：`akit_upstream::h2` 按服务器的上限确定每个连接的流数，在上游的 `connect_timeout` 内拨号，
并且对 `h2`，在服务器不说 h2 时回退到 akio 的 HTTP/1 客户端，与 fit 的 `h2` 一致（I54 加入 `tls_*` 字段）。

**已完成**（akio ADR-110，`f6750e93`）：`H2Client::max_concurrent_streams`、`open_streams` 和
`waiting_streams`，超过上限的请求在客户端中等待（`H2Options::max_pending_streams`，否则
`ClientError::Busy`）；`connect` 使用 `H2Options::happy_eyeballs`；TLS 上若 ALPN 没有选择 `h2`，
拨号以 `NotH2 { alpn }` 失败。未做：`connect_with` 与 `enum { H2, Http1 }`（ADR-110 已否决：竞速属于
`H2Options`，回退时拨 akio 的 HTTP/1 客户端）。I18b 按服务器的上限确定连接容量，在 `connect_timeout`
内对地址竞速（单个地址仍用引擎的超时，A12），遇到 `NotH2` 时对 `h2` 地址经 TLS 说 HTTP/1.1。

## A57 握手之外可用的根证书

**问题。** fit 只在来自文件的证书的证书链能用系统根证书（`x509.SystemCertPool`）校验通过时，才为它装订 OCSP 响应：
用别人给的内容写成的证书（租户的 Kubernetes Secret）不能让网关去访问它指定的响应者，除非它是公共 CA 签发的。akit-tls
用 akio-x509 的 `Verifier` 校验证书链，它接受 `akio_x509::RootStore`；akio-tls 能加载系统根证书（`RootCerts::system()`，
ADR-010 与 ADR-059：macOS 上读钥匙串，其他系统读发行版的证书包），但这个存储是 `RootCerts` 私有的，只能在握手中使用。

**证据。** `crates/akio-tls/src/config.rs`（`afbbb521`）：`pub struct RootCerts(akio_x509::RootStore)` 没有访问方法；
`RootCerts::system()` 用私有的 `crate::system::load()` 构建存储。由 I32（`akit-tls/src/ocsp.rs`）发现。

**建议的 API。** `RootCerts::store(&self) -> &akio_x509::RootStore`（或 `impl AsRef<RootStore>`、
`From<RootCerts> for RootStore`）；或与 akio-tls 共用加载器和缓存的 `akio_x509::RootStore::system()`。

**akit 的用法。** `Ocsp` 在自己的工作线程上用 `RootCerts::system()` 的存储校验来自文件的证书，和 fit 的 `OCSP`
默认的做法一样；运维给出的根证书（`Ocsp::trust_roots`）仍然是替代。在此之前，来自文件的证书只在给出根证书时装订，
所以 `akit run` 为 ACME 的证书装订、不为文件中的证书装订（I32 进展记录中的临时方案）。

**已完成**（akio ADR-123，分支 `claude/a57-a58-a14-a15-a92` 的 `7d1b1670`，已锁定）：
`RootCerts::store()` 与 `From<RootCerts> for RootStore`。akit 的 `Ocsp` 在没有给出根证书（`trust_roots`）时，
对系统根证书验证来自文件的证书，与 fit 相同。

## A58 HTTP 服务能看到 TLS 连接协商出的 ALPN 协议

**问题。** 通过 TLS-ALPN-01 获取证书的监听器在 ALPN 中把 `acme-tls/1` 放在最后（RFC 8737），这样只有单独提供它的、
正在检查挑战的 CA 会协商出它。这样的连接只用于握手：fit 在握手完成后关闭它（fib 的服务端看到 `NegotiatedProtocol`，
不在上面提供 HTTP）。akio-http 的服务端靠前言而不是 ALPN 识别 HTTP/2，也不把 TLS 连接的任何信息交给服务，所以协商出
`acme-tls/1` 后又发送 HTTP/1 请求的客户端会得到服务。这不会泄露什么（握手已经给了它挑战的自签名证书），但和 fit
的做法不同，按需 TLS（I34）也有同样的情况。

**证据。** `crates/akio-http/src/session.rs` 与 `context.rs`（`afbbb521`）：`Service` 无法访问连接的 `TlsInfo`
（`alpn`）；`akio-tls` 的 `Connection::alpn()` 是有的。

**建议的 API。** 要么 `Context::tls()`（请求所在连接协商出的 ALPN 协议和 SNI 名称，明文时为 `None`），要么 `HttpConfig`
的一个设置：握手完成后，关闭协商出的协议不是服务端所讲协议（`http/1.1`、`h2`、无）的 TLS 连接。

**akit 的用法。** 分发器不作应答地关闭 ALPN 为 `acme-tls/1` 的连接（或由 akio 关闭），和 fit 的监听器一样；目前它
被当作 HTTP/1.1 服务。

**已完成**（akio ADR-123，分支 `claude/a57-a58-a14-a15-a92` 的 `7d1b1670`，已锁定），作为 TLS 设置
`ServerConfigBuilder::handshake_only_alpn`：协商到 `acme-tls/1` 的连接在握手完成后关闭，它发送的内容都不会
被处理。akit 的 TLS 监听器设置了它。

## A63 bcrypt 密码哈希

**问题。** fit 的 `basic_auth` 用 bcrypt 哈希（`htpasswd -B` 和 fit 自己的 `hash-password` 生成的 `$2a$`、
`$2b$`、`$2y$`）校验密码。`akio-crypto` 有 PBKDF2 和 HKDF，没有 bcrypt，网关也不应自带一份 Blowfish。

**依据。** `afbbb521` 的 `crates/akio-crypto/src/lib.rs` 和 `kdf.rs`：没有 bcrypt 或 Blowfish。

**建议的 API。** `akio_crypto::bcrypt`：`Hash::parse(&str) -> Result<Hash, ParseError>`（错误中给出原因）、
以常数时间比较的 `Hash::verify(&self, password) -> bool`、`cost`、`Display`；`hash(password, cost)` 与
`hash_with_salt`。与 Go 一致：只读密码的前 72 字节，各次版本号同样处理。

**akit 的用法。** akit-config 用 `Hash::parse` 检查 `password_hash` 并说明不是哈希的原因；`basic_auth` 在
akio 的逻辑线程池上用 `verify` 校验密码（A65）。

**已完成。** 按建议实现，见 `5e0d433c`（ADR-109）：Go、`htpasswd -B` 与 OpenBSD 的测试向量；Blowfish 的表
由 π 的各位数字生成，并与 Go 的表核对。

## A64 每个服务端请求上的客户端已验证证书

**问题。** fit 的 `client_cert` 只放行客户端发送了、且监听器已验证（`tls.client_auth`）证书的请求，并把
证书主题传下去。akio-http 的处理器拿到的是 `Context` 而不是连接；`akio_tls::TlsInfo` 不带对端证书链，
`akio_quic::Connection` 也不提供。

**依据。** `afbbb521` 的 `crates/akio-tls/src/lib.rs`：`TlsInfo` 有 ALPN、SNI、版本、早期数据和 OCSP，没有
证书链，尽管协议核心保存了它（`peer_certificates`，会话恢复时也会还原）；`crates/akio-http/src/message.rs`：
`Request` 只有 `peer`。

**建议的 API。** `Request::peer_certificates: Option<Arc<[Vec<u8>]>>`：客户端发送并经握手验证的证书链，
设置在 HTTP/1.1、HTTP/2 和 HTTP/3 请求上，同一连接的请求共享；另有 `TlsInfo::peer_certificates` 和
`akio_quic::Connection::peer_certificates`。

**akit 的用法。** `client_cert` 拒绝没有证书的请求（403，除非 `optional`），并把叶证书的主题按 Go 的
`pkix.Name.String` 的写法写入 `subject_header`。

**已完成。** 按建议实现，见 `5e0d433c`（ADR-109），另有 `akio_tls::peer_chain`（`PeerChain`），服务端在连接
握手完成后取一次；以 TLS 1.3 早期数据到达的请求没有证书。

## A65 由中间件挂起、之后带着上下文恢复的请求

**问题。** 一次 bcrypt 校验要花几毫秒到几十毫秒的 CPU，`basic_auth` 不能在 I/O 线程上校验密码（规则 1）。
fit 在线程池里校验，请求在此期间等待，之后继续执行下一个中间件和处理器。在 akio 中，中间件可以分离响应并在
线程池里作答（`Context::detach_to_pool`），却无法继续执行链：下一个处理器要的是 `Context`，分离的请求没有。
`run_on_pool` 则把监听器的所有请求都搬到线程池。ForwardAuth（I43）有同样的需求：请求等待授权服务器，之后
继续。

**依据。** `afbbb521` 的 `crates/akio-http/src/context.rs` 和 `pool.rs`：`detach` 给出 `Detached`（只能作答
或流式作答）；`call_on_pool` 把整个上下文移到线程池，但它是 crate 私有的，且只用于开了 `run_on_pool` 的监听器
的全部请求。

**建议的 API。** `Context::suspend(&mut self) -> Option<Suspended>` 与
`Suspended::resume(self, impl FnOnce(&mut Context))`，可在任意线程调用，并像服务端在 `call` 之后那样收尾；
`Context::suspend_to_pool(work)`，线程池满时回 `503`。

**akit 的用法。** `basic_auth` 挂起密码尚未记住的请求，在线程池上校验，再恢复它进入下一个中间件和处理器，
或回 401。I43 的 ForwardAuth 在授权请求完成时恢复请求。

**已完成。** 按建议实现，见 `5e0d433c`（ADR-109）。消息体流式交给处理器的请求不能挂起（akio 在 `call` 之后把
消息体交给该上下文，与 `run_on_pool` 的界线相同）：`basic_auth` 只对带消息体、且密码尚未校验过的请求要求整体
读取消息体（在监听器的 `max_body_bytes` 之内）。以后的版本可以让挂起的请求改为暂停其消息体的读取。

## A75 挂起消息体流式读取的请求

**状态。** 已在 akio 分支 `claude/akit-open-requests` 上实现（`a88c5d7b`，akio 的 ADR-159）；akit 已使用，尚未移动锁定。`Context::suspend` 暂停流式消息体的读取，直到恢复后的处理器接手。`forward_auth`、`basic_auth`、`jwt` 与 `wasm` 不再为挂起请求而要求完整读取消息体；akit-middleware 测试中的 `forward_auth_streams_the_body` 检查 1 MiB 的上传流式到达代理的上游，完整且有序，上游在客户端发出后一半之前就已收到请求。

**问题。** `forward_auth`（I43）和 `basic_auth`（I42）在等待期间挂起请求（`Context::suspend`，A65），之后
恢复它进入下一个中间件和处理器。akio 不能挂起消息体流式交给处理器的请求（`BodyMode::Stream`）：它在 `call`
之后把消息体交给该上下文，上下文因此不能移动。于是这两个中间件都要求整体读取这样的消息体（在监听器的
`max_body_bytes` 之内，默认 16 MiB，或配置所设的值）：在它们之后，代理的上传不再流式，占用的内存是整个消息体
而不是一次读取的量（规则 5 和 8）。fit 的 `forward_auth` 让消息体保持流式：请求被保留等待，消息体不读。

**依据。** `4f7169c4` 的 `crates/akio-http/src/context.rs`：`self.streamed` 时 `Context::suspend` 返回
`None`；`Service::body_mode` 在 `call` 之前询问，一个尚不知道是否会挂起的中间件只能对所有消息体都要求整体
读取。

**建议的 API。** 让 `Context::suspend` 也能挂起消息体流式读取的请求：从挂起起暂停消息体的读取（如同
`BodyReads::hold(true)`），直到恢复后的上下文的处理器注册接收端（`on_body`）并放开读取；此前已到的数据
（至多一次读取的量）留给它。客户端在此期间离开时，像其他挂起的请求一样运行该上下文的 `on_gone`。

**akit 的用法。** `forward_auth`，以及密码尚未记住时的 `basic_auth`，不再要求整体读取消息体：消息体流式
读取的请求被挂起并暂停读取，检查放行后，其后的代理再流式上传。

## A66 `H2Client` 的请求遵守首部超时、空闲超时和 `CancelToken`

**问题。** ADR-108（A36、A37）为 akio 的 HTTP/1 客户端加上了请求的 `response_header_timeout`、
`response_idle_timeout` 和 `cancel`（`CancelToken`），但没有包括 `H2Client`：它忽略这三个字段，就像忽略
`streamed` 一样。到 h2 上游的代理用 fit 同样的超时约束每个交换，并在客户端离开时放弃请求，无论请求处于哪个阶段；
在 h2 上它没有可以交给的东西。A51 要求的是流式请求的重置和整体超时；这里是 HTTP/1 客户端现在能做的其余部分。

**证据。** akio `4f7169c4`：`ClientRequest::response_header_timeout`、`response_idle_timeout` 和 `cancel`
的文档写明"仅 HTTP/1 客户端"；`crates/akio-http/src/h2client.rs` 一个都不读（ADR-108 的"被否决：本次变更不含
`H2Client`"）。由 I17b 经 h2c 的代理发现（`crates/akit-upstream/src/h2.rs`）。

**建议的 API。** 不需要新 API：`H2Client::open` 和 `request` 像 `Client` 一样遵守请求的这三个字段。首部超时
从请求的 END_STREAM（请求体结束）算到最终响应的 HEADERS；空闲超时是两个 DATA 帧之间的最长间隔，在该流的读取
被暂停时停止计时（A52）；令牌被取消时以 `CANCEL` 重置该流。每种情况都以 `ClientError::HeaderTimeout`、
`IdleTimeout` 或 `Cancelled`（`H2Event::Error`）让该流失败一次，连接留给它的其他流。

**akit 的用法。** I18b：`akit_upstream::h2` 的按地址定时检查不再逐流检查首部、静默和令牌（I17b 的权宜之计，
在一个 100ms 的 `TICK` 之内），因其中之一而放弃的流会被重置，而不是任其运行、让其连接停收新流。

**已完成**（akio ADR-111，`d27e6a20`，由 I18b 的会话实现）：按建议，不加新 API。`H2Client::request`
与 `open` 遵守这三个字段：响应头超时从请求的 END_STREAM 到最终的 HEADERS，空闲超时为 DATA 帧之间的间隔
（暂停读取的时间不计），`CancelToken` 现在也覆盖 h2 流；每一种都只重置该流，并以 `HeaderTimeout`、
`IdleTimeout` 或 `Cancelled` 让请求失败一次。I18b 去掉了按地址定时检查中的这些检查。

## A78 每个连接各自的空闲超时

**状态。** 已在 akio 分支 `claude/akit-open-requests` 上实现（`22bc4402`，akio 的 ADR-155）；akit 已使用，尚未移动锁定。`Conn::set_idle_timeout` 与 `Conn::set_idle_counts_writes`。akit-l4 给每个中继的客户端连接和上游连接、每个 UDP 会话的两侧设置服务的空闲超时，并把它们发出的数据也算作活动，由 akio 在各自的 I/O 线程上关闭它们。服务对所有连接的扫描已去掉，只为已拼接的连接保留（akio 看不到它们的字节；它们在 akio 中的空闲超时被关闭；A170 的 `Tunnel::moved`）。akit-listener 不再把引擎的 UDP 空闲超时提高到各服务中最长的那个（`udp_idle`，启动时和重载时）：它只用于 HTTP/3 的对端。测试：akit-listener 的 `l4` 中除 `tcp_idle_timeout` 与 `udp_sessions_expire` 外新增的 `tcp_one_way_is_not_idle`（只下载和只上传的连接都能活过空闲超时，安静下来后关闭）。

**问题。** fit 的四层服务（I51）会关闭在服务的 `idle_timeout` 内两个方向都没有数据的连接或 UDP 会话：默认
TCP 10 分钟、UDP 1 分钟，每个服务各自设定。akio 只有整个引擎的空闲超时：`Config::idle_timeout`（TCP，只算
入站数据）和 `Config::udp_idle_timeout`（UDP 对端，监听器的和 `dial_udp` 的都算），后者也约束 HTTP/3 监听器的
对端。fit 底下的 fib 可以按连接设置（`SetUDPIdleTimeout(-1)` 为服务自己计时的会话关掉引擎的超时）。

**依据。** `4f7169c4` 的 `crates/akio-core/src/config.rs`（`idle_timeout`、`udp_idle_timeout`，作用于引擎
的所有连接）；`Live::set_udp_idle_timeout` 改的是引擎的值，不是某个连接的。`Conn` 没有对应的设置方法。

**建议的 API。** `Conn::set_idle_timeout(Option<Duration>)`，适用于 TCP 连接和 UDP 对端（接受的或拨出的），
可在任意线程调用，为该连接覆盖引擎的值；`None` 为它关掉超时。另加一个选项把出站数据也算作活动
（`Conn::set_idle_counts_writes(bool)`），因为中继只有在两边都不发送时才算空闲；或者由 akit 在中继里同时
刷新两个连接，再由每个连接的计时器读取。

**akit 的用法。** `akit_l4` 按服务的设置为每个连接和会话设定空闲超时，由 akio 在其自己的 I/O 线程上关闭。在此
之前的权宜之计：每个服务在 akit 的定时线程（`akit_upstream::timer`，A45 的权宜之计）上扫描自己打开的连接，
间隔为较短空闲超时的四分之一（10 毫秒到 1 秒之间）；akit 把引擎的 `udp_idle_timeout` 提高到各服务中最长的那个
（`Live::set_udp_idle_timeout`，每次重载时更新），以免 akio 先关闭会话。

## A79 带各自连接超时的 `Engine::dial`

**状态。** 已在 akio 分支 `claude/akit-open-requests` 上实现（`22e038cc`，akio 的 ADR-154）；akit 已使用，尚未移动锁定。`akio::DialOptions` 与 `Engine::dial_with`：akit-l4 以上游的 `connect_timeout` 拨出 TCP 上游的 IP 字面量（`dial_udp` 不需要：UDP 没有握手）。

**问题。** 四层服务（I51）像 fit 那样在上游的 `connect_timeout` 内拨号上游地址。`Engine::dial` 和
`Engine::dial_udp` 用的是引擎的 `Config::connect_timeout`，所有拨号共用一个；`akio::dns::HappyEyeballs` 每次
尝试有自己的超时，但只有一个地址时同样用引擎的。这是 A12 在非 HTTP 拨号上的缺口。

**依据。** `4f7169c4` 的 `crates/akio/src/lib.rs`（`Engine::dial`、`dial_udp`、`dial_from` 都不接受超时）；
`crates/akio/src/dns.rs`（`HappyEyeballs::dial` 对单个地址直接调用 `engine.dial`）。

**建议的 API。** `Engine::dial_with(addr, DialOptions { connect_timeout, .. }, acceptor, on_error)`，以及让
`HappyEyeballs::dial` 对单个地址也使用它的 `connect_timeout`。

**akit 的用法。** `akit_l4` 在上游的 `connect_timeout` 内拨号每个地址。在此之前，引擎的连接超时取各上游中最短
的（`akit_listener::engine`，与 A12 相同），主机名解析出的多个地址用 `HappyEyeballs` 以上游的超时竞速。

## A90 由调用方自己的过滤器设置流式响应的编码

**问题。** fit 的 `compress` 中间件（I47）边写边压缩流式响应（代理的响应），有自己的协商（在它提供的编码中按 q 值，
相同时按顺序）、自己的适用条件（除 206 外所有带消息体的状态码，`no-transform`、`Content-Range`、声明长度小于
`min_bytes`）、弱标签，以及同时压缩的响应数上限（`max_in_flight`），每个名额在响应结束时归还。akio 的 `compress`
中间件的选择与之不同，而且只有它能给流式消息体设置编码。

**依据。** `4f7169c4` 的 `crates/akio-http/src/message.rs`（`Response::stream_coding` 和 `streaming` 是
`pub(crate)`）、`crates/akio-http/src/coding.rs`（`StreamCoding` 是 `pub(crate)`）、`crates/akio-http/src/middleware.rs`
（由 `compress` 的过滤器设置）。没有任何机制告诉过滤器流式响应的消息体何时结束。

**建议的 API。** 公开的 `Coding`（gzip、deflate、br、zstd，带级别和窗口）、`Response::is_streaming`、
`Response::set_stream_coding(Option<Coding>)`，以及 `Response::keep_until_sent(value)`：随响应保留到发出为止的值
（流式响应保留到其 `BodyStream` 结束或被丢弃），它被丢弃时归还名额。

**akit 的用法。** `akit-middleware` 的 `compress` 过滤器像 fit 一样选择编码，在流式头部上设置编码并把名额的守卫保留
在那里；完整消息体由它自己用 akio 的压缩器压缩。**已在** akio 分支 `claude/a90-a91-compress`（`b5cd3f25`，ADR-112）
上实现，尚未合并。

## A91 `Files` 为内存中的文件保存压缩副本

**问题。** fit 静态处理器的 `compress` 把内存中的文件也按客户端要的每种编码各存一份压缩副本，在文件线程池上以压得小
的级别做一次，此后直接提供，任何请求都不必再压缩它。

**依据。** `4f7169c4` 的 `crates/akio-http/src/files.rs` 提供磁盘上的压缩孪生文件（`twins`，ADR-100），把小文件
保存在内存中（`max_cached_bytes`），但不做副本。

**建议的 API。** `Files::compress(&["br", "zstd", "gzip"])`：内存中足够大、类型可压缩的文件，每种编码一份副本，
在客户端首次首选该编码时在磁盘线程池上制作，随文件的缓存项保存；有自己的标签，不支持范围；孪生文件优先。

**akit 的用法。** `static` 处理器把它的 `compress` 传给它。**已在** akio 分支 `claude/a90-a91-compress`（`b5cd3f25`，
ADR-112）上实现，尚未合并。未做：把副本计入缓存的内存上限（A15）。

## A92 从磁盘文件发送的消息体按流编码压缩

**问题。** fit 的 `compress` 中间件压缩处理器写出的一切，包括从磁盘读取的大静态文件。akio 发送文件消息体
（`Response::file`，大于 `max_cached_bytes` 的文件）用 `sendfile(2)` 或在传输层读取；过滤器无法给它设置编码，
也不能在 I/O 线程上读取文件来编码（规则 1）。

**依据。** `4f7169c4` 的 `crates/akio-http/src/message.rs`（`FileBody`）、`context.rs` 和 `h2.rs`（文件消息体原样
发送）；`Response::set_stream_coding`（A90）只作用于流式消息体。

**建议的 API。** 设置了流编码的文件消息体在磁盘线程池上分块读取并编码，各块像流式消息体那样写出，受连接的背压约束
（队列排空后再读下一块），并删除其 `Content-Length`。

**akit 的用法。** `compress` 中间件像对流式消息体一样给文件消息体设置编码。在此之前，来自磁盘的消息体不压缩，进度
文件把它列为与 fit 的差异。

**已完成**（akio ADR-124，分支 `claude/a57-a58-a14-a15-a92` 的 `7d1b1670`，已锁定）：响应过滤器设置了
流编码的文件消息体，在磁盘池上以 64 KiB 分片读取、编码并写出，受连接的背压控制。akit 的 `compress` 中间件
也压缩从磁盘发送的消息体。

## A93 HTTP/1 客户端在 `101` 时交出连接

**问题。** WebSocket 代理（I49）把客户端的握手作为 HTTP/1.1 upgrade 发往上游，上游回答 `101 Switching
Protocols` 后，把它的连接与客户端的接起来，如同 fit 的 `pool.SendUpgrade` 和 `resp.Tunnel()`。akio-http 的
`Client` 无法交出连接：它把 `101` 当作没有响应体的响应，结束交换并把连接放回 keep-alive 池，之后到达的字节被当作
垃圾并关闭连接。

**依据。** `f6750e93` 的 `crates/akio-http/src/client.rs`，`ClientConn::advance`（`101` 被视为 `no_body`，
`complete` 把连接放回池中；`RState::Idle` 收到没人要的字节时关闭连接）。`ResponseHandler` 和 `ResponseBody` 都不
交出连接。

**建议的 API。** `ClientRequest::upgrade(protocol)` 与 `ResponseHandler::on_upgrade(&ResponseHead, &RawConn) ->
Option<Box<dyn RawHandler>>`：对请求升级的请求收到 `101` 时，请求结束，连接连同服务端在头部之后发送的内容作为
字节流交给返回的处理器（`RawConn`：`send`、`hold_reads`、`on_drain`、`queued_bytes`）。

**akit 的用法。** `akit_upstream::Exchange::on_upgrade` 把它传下去，归还该地址的名额，并在连接关闭前把它计入该地址
的连接数；`akit_proxy` 的 `websocket` 把它与客户端一侧接起来，双向背压。已由本迭代在 akio 中完成（ADR-113，分支
`claude/a93-a94-tunnels`，`30cdf93a`），待合入 akio 的 main。

## A94 对 HTTP/2 扩展 CONNECT 的流式 `2xx` 应答即隧道

**问题。** HTTP/2 或 HTTP/3 客户端用扩展 CONNECT（RFC 8441、RFC 9220）打开 WebSocket；代理要等上游切换后才能
带着上游的字段应答，因此不能用 `Context::upgrade_websocket`（它立即以自己的选择应答，并在服务端终结 WebSocket）。
akio 的 HTTP/2 服务端已把扩展 CONNECT 作为流式请求分发（其 DATA 交给 `on_body`，可用 `BodyReads` 暂停），可由
流式响应应答，但只有 `upgrade_websocket` 会把流标记为隧道：客户端一半仍开着时结束的流式 `200` 以
`RST_STREAM NO_ERROR` 收尾，截掉客户端最后的字节（其关闭帧的回应）。

**依据。** `f6750e93` 的 `crates/akio-http/src/h2.rs`，`Core::finish_if_done`（只有 `st.tunnel` 会让对端一半保持
打开；只有 `upgrade_websocket` 所用的 `start_tunnel` 设置它）。HTTP/3（`akio-h3`）本就让流的两个方向分开。

**建议的 API。** 不需要新 API：对扩展 CONNECT 的流式（`stream_response`）`2xx` 应答使该流成为隧道，与
`upgrade_websocket` 的 `200` 相同，对端一直不结束其一半时同样延迟后重置。

**akit 的用法。** HTTP/2 或 HTTP/3 WebSocket 的客户端一侧就是它的流式请求和一个流式 `200`。已由本迭代在 akio 中
完成（ADR-113，与 A93 一起）。

## A108 HTTP/1 客户端的 TLS 服务器名

**问题。** fit 的 `tls_server_name`（I54）是校验 `h2` 上游证书所用、并在 SNI 中发送的名字，代替每个地址的
主机名：经 `10.0.0.5:443` 访问、证书却写着 `app.internal` 的上游。`H2Client::connect` 把 TLS 名字与主机分开
传入，但在 ALPN 中选择 HTTP/1.1 的地址及其探测走的是 akio-http 的 `Client`，它总用 URL 的主机名；URL 也不能
改写成那个名字，因为连接就是发往 URL 的主机。

**依据。** `c5cf4353` 的 `crates/akio-http/src/client.rs`，`Client::dial`（`Tls::client(cfg, &key.host,
acceptor)`）；`Client`、`ClientOptions`、`ClientRequest` 都无法设置该名字。

**建议的 API。** `Client::with_tls_server_name(name)`：每个 `https://` 连接都在 SNI 中发送 `name` 并以它校验
证书；连接仍按主机和端口入池；空名字恢复 URL 的主机名。

**akit 的用法。** `h2` 连接池的 HTTP/1 客户端（回退用）及其探测的客户端都带上上游的 `tls_server_name`。
已由本迭代在 akio 中完成（ADR-117，分支 `claude/a108-a109-upstream-tls`，`252fba42`），待合入 akio 的 main。

## A109 构建配置时检查客户端证书的私钥

**问题。** fit 用 Go 的 `tls.LoadX509KeyPair` 加载 `tls_cert_file` 和 `tls_key_file`，它拒绝不属于该证书的
私钥，并在编译配置时在该字段上报告。akio-tls 的 `ClientConfigBuilder::build` 解析私钥后没有像
`ServerConfigBuilder::build` 那样与叶证书比对，不匹配的一对也能构建出来，之后每次索要证书的握手都失败。

**依据。** `c5cf4353` 的 `crates/akio-tls/src/config.rs`，`ClientConfigBuilder::build`
（`CertKey::new(chain, key.parse())`；服务端调用会比对公钥的 `certified_key`）。

**建议的 API。** 不需要新 API：`ClientConfigBuilder::build` 像服务端一样检查客户端证书链，失败时报
`private key does not match the certificate`。

**akit 的用法。** `akit_tls::UpstreamTls::load` 在编译配置时于 `upstreams[i].tls_cert_file` 报告不匹配，与 fit
一致。已由本迭代在 akio 中完成（ADR-117，与 A108 一起）。

## A111 响应过滤器在流式消息体发出时看到它

**问题。** 响应缓存（I67）与 fit 一样，在响应发往客户端的同时保留一份，全部发完后才存下，从不扣住响应。
响应过滤器能看到流式响应（`Context::stream_response`、`Detached::stream_response`，即代理超过 64 KiB 的
消息体）的响应头，却看不到它的消息体：写入从 `BodyStream::write` 直接进入传输层，也没有办法知道消息体是
完整结束、被截断还是带 trailer 结束。

**证据。** 在 `c5cf4353`：`crates/akio-http/src/context.rs`，`start_stream` 与
`BodyStream::write` / `finish` / `finish_with_trailers`。

**建议的 API。** `Response::tap_body(impl BodyTap)`，由过滤器设置在流式响应头上；
`BodyTap::data(&[u8])` 在每次写入经过流编码之后调用，`BodyTap::end(TapEnd)` 最后调用一次
（`Finished`、`Trailers`、`Cut`）。

**akit 的用法。** 缓存的过滤器给可存储的流式响应设置旁路，复制经过的字节（每个响应和每个 zone 都有上限），
在 `Finished` 时存下。已由本迭代在 akio 中完成（ADR-116，与 A112、A113 一起）。

## A112 三种格式的 HTTP 日期

**问题。** 缓存要读 `Date`、`Expires`、`Last-Modified` 和 `If-Modified-Since`，RFC 9110 第 5.6.7 节要求
接收方接受三种格式，fit 用 Go 的 `http.ParseTime` 正是如此。akio 只在 `files.rs` 中私有地解析 IMF-fixdate。

**建议的 API。** `akio_http::parse_http_date(&str) -> Option<u64>`。

**akit 的用法。** 用于缓存读取的每个日期。已由本迭代在 akio 中完成（ADR-116）。

## A113 在内层过滤器之后运行的响应过滤器

**问题。** 过滤器按注册顺序运行，中间件在调用所包裹的处理器之前注册的过滤器，先于其内层中间件的运行：放在
`compress` 前面的缓存会在响应被压缩之前存下它。fit 的响应头钩子由内向外运行；akit 的中间件依赖 akio 现有
的顺序，不能对所有人改变。

**建议的 API。** `Context::add_outer_response_filter(f)`：外层过滤器在所有普通过滤器之后运行，后添加的先运行。

**akit 的用法。** 缓存的过滤器是外层过滤器，因此 `compress` 选择的每种编码各是一个变体。已由本迭代在 akio 中
完成（ADR-116）。

## A105 请求的对端是受信任 PROXY 头所指的客户端

**问题。** 位于负载均衡器后面的 HTTP 监听器像 fit 的 `proxy_protocol` 那样从 PROXY 头取得客户端地址：头所指的
客户端就是请求的客户端，体现在 `X-Forwarded-For`、访问日志、`remote_ip` 匹配、限流与 `ip_hash` 中，而 akit 都从
`Request::peer` 读取。akio-mux 的 `ProxyProtocol` 层（A4）读出头并挂到连接上，但 akio-http 用套接字的对端填
`Request::peer`，请求处理函数又看不到连接，所以 akit 拿不到这个头。

**证据。** 在 `c5cf4353`：`crates/akio-http/src/session.rs` 构造 `Request { peer: c.peer_addr(), .. }`，并把
`c.peer_addr()` 交给 HTTP/2 会话；ADR-095 把“在那里使用 `proxy::client_addr`”留给以后的改动。

**建议的 API。** 不需要新 API：`Request::peer`（以及 `Context::peer`）取 `akio_mux::proxy::client_addr(conn)`，
即该层挂上的头若给出了地址就取其源地址，否则取套接字的对端；`Conn::peer_addr` 不变。

**akit 的用法。** `akit-listener` 在带 `proxy_protocol` 的监听器（TCP 上的 HTTP，在 TLS 之前）前面放
`ProxyProtocol`，信任其 `trusted` 地址；此后所有读取客户端地址的功能读到的都是头里的地址。已由 I52 在 akio 中
完成（ADR-118，分支 `claude/a105-proxy-peer`，`e3f03a32`），待合并到 akio 的 main。

## A117 从 `akio` 门面取得应用自己的有界线程池

**状态。** 已在 akio 分支 `claude/akit-open-requests` 上实现（`57a942af`）；akit 已使用，尚未移动锁定。从门面取得 `akio::{Pool, PoolConfig, Rejected, Job}`：akit-cache 的磁盘池使用 `akio::Pool`，akit 不再依赖 `akio-pool`。

**问题。** 规则 4 要求会阻塞的工作在 akio 的逻辑线程池或 akit 自己的有界线程池上运行。缓存的磁盘层（I68）需要
一个与逻辑线程池分开的线程池，这样卡住的磁盘既不会拖住逻辑线程池上的处理器，也不会拖住其他东西，正如 fit 的
缓存有自己的文件池、akio 的 `Files` 有自己的 `disk_pool`。akio 有这个线程池（`akio_pool::Pool`，位于
`Conn::spawn_blocking` 之后），`akio` 门面重新导出了 `PoolConfig` 和 `PoolStats`，却没有导出 `Pool`，所以应用
能构造一个用不上的 `PoolConfig`。

**证据。** 在 `e9891b52`：`crates/akio/src/lib.rs` 中 `use akio_core::{.., Pool, ..}`（私有）与
`pub use akio_core::{.., PoolConfig, PoolStats, ..}` 并列；`akio-pool` 的清单称其为 "akio internals ...
(use `akio`)"。

**建议的 API。** 从 `akio` 执行 `pub use akio_core::Pool`（连同 `Pool::try_execute` 接收并退回的 `Rejected`
与 `Job`），并在文档中说明它是供应用自己的阻塞工作使用的线程池。

**akit 的用法。** `akit-cache` 的磁盘线程池（`disk.rs`）：用 `Pool::new` 建立至少 16 个、每个 CPU 4 个线程、
队列 4,096 的线程池，每个文件操作都用 `try_execute` 提交。期间 akit-cache 直接依赖 `akio-pool`，与所有 akio
crate 同一个提交（权宜之计，记录在进度日志中）；此需求进入 akio 的 main 后改用 `akio::Pool`。

## A135 拨号 Unix 域流套接字，以及在其上的 HTTP 客户端

**问题。** Docker 提供者（I58）通过 Engine API 列出容器、跟随守护进程的事件，守护进程默认在
Unix 域套接字 `/var/run/docker.sock` 上提供这个 API。规则 2 要求 akit 的请求走 akio 的异步客户端；
akio 的引擎只能拨 TCP，它的 HTTP 客户端会解析 URL 的主机名，所以 akit 只能用自己的阻塞客户端
才能连到这个套接字。

**证据。** 在 `e9891b52`：`Engine::dial` 和 `dial_from` 接受 `SocketAddr`；
`akio_sys::connect_nonblocking` 只创建 `AF_INET`/`AF_INET6` 套接字；epoll 和 io_uring 的
`finish_connect` 按 IP 地址读取对端和本端地址；`Client::dial` 解析 `key.host` 再拨这些地址。

**建议的 API。** `Engine::dial_unix(path, acceptor, on_error)`：像拨出的 TCP 连接一样服务的 Unix
域连接（`peer_addr` 和 `local_addr` 是固定的 `UNIX_ADDR`）；以及
`Client::with_unix_socket(Option<PathBuf>)`：该客户端的每个请求都发往这个套接字，URL 的主机仍是
`Host` 字段，也仍是空闲连接的键。

**akit 如何使用。** 对 `unix://` 端点，`akit_provider::docker` 用 `with_unix_socket` 构建客户端，
在其上发出 `GET /events` 和 `GET /containers/json`，回调在 akio 的 I/O 线程上。已由 I58 在 akio
中完成（ADR-120，分支 `claude/a135-unix-dial`，`0f2c419b`），待合并到 akio 的 main。

## A148 请求到达的地址

**状态。** 已在 akio 分支 `claude/akit-open-requests` 上实现（`22bc4402`，akio 的 ADR-157）；akit 已使用，尚未移动锁定。`Request::local` 与 `Context::local_addr`。FastCGI 处理器的 `SERVER_ADDR` 和 `SERVER_PORT` 是请求到达的地址，与 fit 取自 TCP 连接的相同；没有该地址时（端口为 0：Unix 域套接字）照旧为空，端口取 `Host` 字段的端口。在 HTTP/3 上 akio 给出 UDP 套接字的地址，akit 会使用它，而 fit（只从 TCP 连接取地址）此时 `SERVER_ADDR` 为空。测试：处理器 `params` 中的 `server_address`，以及 akit-handler 的 `fastcgi` 中的 `params`。

**问题。** FastCGI 应用通过 CGI 的 `SERVER_ADDR` 和 `SERVER_PORT`（PHP 的 `$_SERVER['SERVER_ADDR']`）读取请求到达
的地址和端口，fit 从连接的本地地址取得它们。基于 akio `Context` 的 handler 能看到请求的对端（`Request::peer`），
却看不到请求所在连接的本地地址，所以 akit 的 `fastcgi` handler（I75）发送空的 `SERVER_ADDR`，`SERVER_PORT` 取自
`Host` 字段（或 80、443），fit 只在连接不是 TCP 时才这样做。绑定在多个地址（`0.0.0.0`、`[::]`）上的监听器同样
无法区分；访问日志的 `server_addr` 和基于它的匹配器也是如此。

**证据。** 在 `e9891b52`：`crates/akio-http/src/message.rs` 有 `Request::peer`，没有本地地址；`Context` 有
`peer()`，没有另一端的地址；`akio_core::Conn::local_addr` 存在，但请求处理器看不到连接。

**建议的 API。** `Request::local: SocketAddr`（或 `Context::local_addr()`），与 `peer` 一样填入：HTTP/1.1 和
h2 上是连接的本地地址，h3 上是 UDP 套接字的地址（没有时为未指定地址，如虚拟连接）。

**akit 的用法。** `fastcgi` handler 的 `SERVER_ADDR` 和 `SERVER_PORT`，与 fit 一致；以后任何指明请求到达地址的
字段或匹配器。

## A132 代理隧道的上游连接建立后再检查

**问题。** fit 的正向代理（监听器的 `socks`、`forward_proxy` 处理器）按目的主机名解析出的地址判定它，并且因名字
而异：`allow` 中写明的名字只会被 `deny` 网段或对内部地址（回环、链路本地、组播、未指定、本机自身）的拒绝所拒绝，
其他名字则需要某个 `allow` 网段包含其地址。本机自身地址只有在打开的连接上才看得出来：来源地址等于目的地址。
fit 在连接建立后、发送任何数据之前判定，这样 DNS 无法让检查与拨号得到不同答案。akio-socks 有
`ProxyConfig::destinations`，它看到解析后的每个地址，却不知道名字和本地地址；还有 `Socks::allow`，它看到的
是未解析的名字。在受信任的 PROXY 头之后，fit 检查的是该头所指的 SOCKS 客户端；akio-socks 的访问钩子看到的是
套接字的对端。

**证据。** 在 `e9891b52`：`crates/akio-socks/src/lib.rs` 中，`Destinations::allows(SocketAddr)` 在拨号前
过滤解析出的地址；`Request::client` 是 `c.peer_addr()`。

**建议的 API。** `ProxyConfig::connected: Option<Connected>`，`Connected = Arc<dyn Fn(&Dest, SocketAddr,
SocketAddr) -> bool>`：上游连接打开后在其 I/O 线程上调用，参数是所请求的目的地以及远端和本地地址；返回 `false`
时关闭连接，请求按不允许失败（SOCKS5 2、SOCKS4 `0x5b`、HTTP 502），不再尝试其他地址。`Request::client` 为
`akio_mux::proxy::client_addr(conn)`。

**akit 的用法。** `akit_l4::forward::Rules::proxy_config` 把 `destinations` 设为 `Any`，在访问钩子（HTTP 则在
处理器）中按所请求的目的地判定请求，在 `connected` 中判定地址（fit 的 `Rules.resolved` 与
`netguard.Refused`）。由 I55 在 akio 中实现（ADR-119，分支 `claude/a132-a133-socks-rules`，`9b096d0d`），
待合入 akio 的 main。

## A133 代理自己的连接超时

**问题。** fit 的代理有 `connect_timeout`（10 秒）：解析与连接最多用这么久，超时后 HTTP 应答 `504`、SOCKS5 应答
“主机不可达”，与 SOCKS 握手的超时分开。akio-socks 的 `handshake_timeout` 覆盖从问候到连接的全过程，超时只关闭
客户端而不应答。

**证据。** 在 `e9891b52`：`crates/akio-socks/src/guard.rs` 只有握手与空闲超时；超时触发时调用 `client.close()`。

**建议的 API。** `ProxyConfig::connect_timeout: Option<Duration>`，从 `CONNECT` 请求到上游连接建立；超过后
应答 SOCKS5 4、SOCKS4 `0x5b`、HTTP `504`，然后关闭。

**akit 的用法。** 每个正向代理的 `connect_timeout`，握手超时为 10 秒（fit 的 `OpeningTimeout`）加上它。与 A132
一起由 I55 在 akio 中实现（ADR-119）。

## A134 经 HTTP/2 和 HTTP/3 的 CONNECT 隧道

**问题。** fit 的 `forward_proxy` 在 HTTP/1.1 连接、h2 或 h2c 流（RFC 9113 §8.5）和 h3 流（RFC 9114 §4.4）上
都能建立 CONNECT 隧道。akio-http 只把扩展 CONNECT（带 `:protocol`，A94）的 HTTP/2 流作为隧道分发；akio-socks
的 `connect_proxy` 用 `Context::upgrade_raw` 建立隧道，而它只支持 HTTP/1：在 HTTP/2 流上返回 `false`，请求永远
得不到应答。

**证据。** 在 `e9891b52`：`crates/akio-http/src/h2.rs` 只在 `req.protocol.is_some()` 时设置
`st.connect`/`streaming`；`Context::upgrade_raw` 的文档写明 “HTTP/1 only; `false` otherwise”；
`connect_proxy_with` 忽略其返回值。

**建议的 API。** HTTP/2 或 HTTP/3 流上的普通 CONNECT 立即分发，其 DATA 作为请求体流式送达；对它流式发出的
`2xx` 打开一条两个方向分别关闭的隧道（与 A94 对扩展 CONNECT 的处理相同）；`connect_proxy` 以与 HTTP/1.1 隧道
相同的背压、超时和检查把这样的流中继到上游。

**akit 的用法。** `forward_proxy` 处理器把每个 CONNECT 交给 `connect_proxy`；在此之前，HTTP/2 或 HTTP/3 流上的
CONNECT 应答 501（权宜之计，记录在进度日志中）。

**已实现**（akio ADR-122）：akio-http 立即分派 HTTP/2 的 CONNECT（只带 `:method` 和 `:authority`，目标为
authority），akio-h3 在收到头部时分派；流式的 `2xx` 即为隧道。`connect_proxy` 在该流上中继，检查、超时、状态码
与 HTTP/1.1 隧道相同，双向背压；客户端的 END_STREAM 关闭上游的发送方向（新增的
`Conn::shutdown_write_after_send`）。`H2Client` 也能发送这样的 CONNECT。501 已去掉。

## A165 插件用的 WebAssembly 运行时

**问题。** fit 在路由的每个请求上运行 WASM 插件（决策 017：wazero，fit 自己的 ABI；决策 018 和 023：Proxy-Wasm
子集，其请求和响应回调），在自己的池上运行，有时间和内存上限。akit 不使用 `unsafe`，也没有异步运行时（规则 1 和
21），无法自带 WebAssembly 运行时，而 akio 还没有。

**证据。** 在 `8453b60c`：akio 中没有任何 crate 解码或运行 WebAssembly；akio-http 有同步的响应过滤器
（`add_response_filter`）和 body tap（ADR-116），但没有能扣住响应头、或让响应 body 经过别处进行的调用、直到该
调用应答的机制。

**建议的 API。** 在 akio 的
[ADR-125](https://github.com/lesismal/akio/blob/main/docs/adr/125-wasm-runtime-for-plugins.zh-CN.md)
中设计（提议中；合并前在 akio 分支 `claude/wasm-design-95c5ec` 上）：新 crate `akio-wasm`，
`#![forbid(unsafe_code)]`，无依赖，一个 WebAssembly 2.0 核心（不含 SIMD）的解释器（即 Go、TinyGo 和 Rust guest
生成的内容）；`Module`、`Linker`、`Instance`，有内存和栈上限，以及按基本块检查的每次调用预算（截止时间、fuel、
中断）；WASI preview 1 子集；`InstancePool`，即拥有实例的线程，带有界的共享队列和每实例队列。I72 的响应阶段需要
akio-http 的两个钩子（H1：扣住响应头，直到别处的调用把它交回；H2：流式 body 由别处进行的调用逐次过滤），即 fit 向
fib 提出的 A41 和 A46，在 I72 开始时单独提出。里程碑 W1–W6 见 ADR；I71 需要 W1–W4 和 A33。

**akit 的用法。** `akit-plugin` 在 `akio-wasm` 的安全 API 上以 akit 的名字实现 fit 的 ABI（模块 `akit`，决定 037；`akit_sync` 的名字被调用
时 trap）和 Proxy-Wasm 的宿主函数，挂起每个请求（`Context::suspend`，ADR-109），调用返回时从池上恢复它，就像 fit
的 `wasm` 中间件在 fib 上所做的那样。

**已实现 W1–W4**（akio ADR-125，已接受；分支 `claude/akio-wasm-w4-445f36`，`a2373416`，与 A33 一起合并在
`claude/i71-akio-base`（`1ae0a05f`）上；akit 锁定其上加了 W6 的 `dad77a7a`，已在 akio 的 `main` 中）：解码器和校验器、解释器、宿主
API（`Linker`、`Caller`、类型化函数）和 WASI preview 1，以及 `InstancePool`（每个任务有截止时间，队列满时拒绝并
交回任务，trap 后重建实例）。I71 在其上运行 fit 的 ABI（`akit-plugin`）；W5（测量其开销）和 W6、以及响应钩子
（H1、H2）留给 I72 和基准测试任务。

## A166 由别处进行的调用决定时扣住响应头

**状态。** 已在 akio 分支 `claude/akio-wasm-w6-afc4f2` 上实现（`dad77a7a`），即 akio 的
[ADR-128](https://github.com/lesismal/akio/blob/main/docs/adr/128-held-response-heads-and-body-filters.zh-CN.md)，
ADR-125 的里程碑 W6；已在 akio 的 main（`dad77a7a`），已锁定。

**问题。** fit 在插件的池上调用 Proxy-Wasm 插件的 `proxy_on_response_headers`（决策 023，借助 fib 的 A41
`OnHeaderAsync`）。akio-http 的响应钩子，即响应过滤器（`add_response_filter`、`add_outer_response_filter`），在
确定响应头的地方运行（常常是 I/O 线程）并当场决定：akit 不能在那里运行插件（规则 4），也无法扣住响应头直到池应答。

**证据。** 在 akio `1ae0a05f`：`Finish::apply` 在 `Out::send` 和 `start_stream` 中同步运行过滤器，它们一返回响应
头就发出；没有任何机制扣住它。

**实现。** `Context::hold_response_head(timeout, f: impl FnOnce(HeldHead, &Request) + Send)`。`f` 在响应头本该
发出的地方运行，在普通响应过滤器和附加字段之后、外层过滤器之前；它把 `HeldHead` 交出去后返回。`HeldHead` 提供
`status`、`headers`、`headers_mut`、`body`（整体 body）、`is_live`，以及可从任意线程调用的 `resume()`、
`respond(Response)`（以本地响应取而代之：与 fib 不同，akio 可以做到，因为什么都还没发出）和 `fail()`；被丢弃即失败。
失败或截止时间会切断响应（关闭 HTTP/1 连接，重置 h2 与 h3 的流，`End::Gone`）。期间整体响应整体等待，流式 body 写入
的内容最多扣住 4 MiB（计入 `BodyStream::queued_bytes`，按其限速的生产者像遇到慢客户端一样等待）。对 `CONNECT` 和升级
的响应不经过它，与 fib 相同。HTTP/1.1、h2 和 h3 一致。

**akit 的用法。** 对导出 `proxy_on_response_headers` 的 Proxy-Wasm 插件，`akit-plugin` 为它放行的每个请求注册
一个扣住钩子，并在钩子中把调用排给持有该请求上下文的实例（`InstancePool::submit_to`），带上响应头的字段；完成回调应用
插件的修改并恢复，或以 `respond` 发出其本地响应，或按 `on_error` 使响应失败。请求阶段记录的对响应的修改先行应用（与
现在一样用响应过滤器）。

**I72 起已使用**（`crates/akit-plugin/src/response.rs`）：如上，只为导出 `proxy_on_response_headers` 的过滤器
注册扣住，最长 `wait_timeout` + `timeout` + 1 秒；它发出的本地响应用 `HeldHead::respond` 发送
（[决定 011](decisions/011-proxy-wasm.zh-CN.md)）。

## A167 由别处进行的调用过滤响应 body

**状态。** 已在 akio 分支 `claude/akio-wasm-w6-afc4f2` 上实现（`dad77a7a`），即 akio 的 ADR-128，ADR-125 的
里程碑 W6；已在 akio 的 main（`dad77a7a`），已锁定。

**问题。** fit 在 body 写出时于插件的池上调用 `proxy_on_response_body` 和 `proxy_on_response_trailers`（决策
023，借助 fib 的 A46 `OnBodyFilterAsync`）。akio-http 的 body 钩子，即流编码（ADR-112）和 body tap（ADR-116），在
写 body 的线程上运行，而 tap 只能看到：没有机制让别处进行的调用替换 body、把它扣到末尾或修改其 trailer。

**证据。** 在 akio `1ae0a05f`：`BodyStream::write` 立即编码并写出；`BodyTap::data` 得到一份拷贝，不返回任何东西。

**实现。** `Context::add_body_filter(impl BodyFilter)`：
`BodyFilter::filter(&mut self, BodyChunk { data, end, trailers }, done: FilterDone)` 与
`BodyFilter::abort(&mut self)`；从任意线程调用 `FilterDone::done(data, trailers)` 或 `fail()`。一次一个调用，带上次
以来写入的全部内容；期间写入的内容被扣住（最多 4 MiB），交给下一次调用。最后一次调用（`end`）带 trailer（没有则为
空），可以修改或添加。输出交给下一个 body 过滤器，再经过流编码（因此 `compress` 编码的是插件的输出，插件看到未编码的
body）和 tap；由客户端限速（连接积压超过 256 KiB 时下一次调用等待）。整体响应以流的形式、不带 `Content-Length`，在一次
最后调用中经过它；文件 body 在磁盘池上读入过滤器。调用失败、`FilterDone` 被丢弃或超过上限都会切断响应；`abort` 得知
在最后一次调用之前结束的响应。对 `HEAD`、`1xx`、`204`、`304`、`CONNECT` 和升级不调用。`on_end`（A48）在最后一次调用
的输出发出之后运行，done、log 与 delete 回调就在那时进行。HTTP/1.1、h2 和 h3 一致。

**akit 的用法。** 对导出 `proxy_on_response_body` 或 `proxy_on_response_trailers` 的 Proxy-Wasm 插件
（`response: all`），`akit-plugin` 添加一个 body 过滤器，其调用排给持有该请求上下文的实例：`proxy_on_response_body`
处理插件扣住的内容（暂停时以空内容应答，到末尾时以扣住的全部内容应答，最多为插件的 `max_body_bytes`），最后一次调用
以 trailer 调用 `proxy_on_response_trailers`。`on_end` 把 `proxy_on_done`、`proxy_on_log` 和 `proxy_on_delete`
排入队列。`response: headers` 不注册 body 过滤器，文件 body 因此仍用 `sendfile`。

## A168 只提供先验知识的 HTTP/2

**状态。** 已在 akio 分支 `claude/i79b-akio` 上实现（I79b，2026-11-26），尚未进入 akio 的 main：`HttpConfig::http1`（默认 `true`；为 `false`
时，不以 preface 开头的连接收到 `GOAWAY` `PROTOCOL_ERROR` 并被关闭，也不接受 `Upgrade: h2c`），即 akio 的 ADR-174。akit 的
I79b 分支为只有 `h2c` 的监听器设置它，并去掉“尚不支持”；akit 的 main 随锁定版本的更新使用它。

**问题。** fit 中 `protocols: [h2c]` 的监听器只提供先验知识的 HTTP/2，不提供其他协议，fit 基准配置的 8081 端口就是这样。
akio-http 的服务端对不以 HTTP/2 前言开头的连接总是按 HTTP/1.1 处理，因此 akit 在启动时拒绝这样的监听器
（`not supported yet: protocols h2c without http/1.1`），其基准配置在 `h2c` 旁边还列出了 `http/1.1`。

**证据。** 在 akio `dad77a7a`：`HttpConfig` 有 `h2: Option<H2Config>` 可关闭 HTTP/2，但没有关闭 HTTP/1 的设置；
`Session` 把没有前言的连接都当作 HTTP/1 读取。

**建议的 API。** `HttpConfig::http1: bool`（默认 `true`）：为 `false` 时，不以 HTTP/2 前言开头的连接被关闭（或者像 Go 的
仅 h2c 服务端那样，在缺失的前言之后回一个 GOAWAY），`Upgrade: h2c` 请求也不接受。

**akit 将如何使用。** `akit-listener` 的 `http_config` 按监听器是否列出 `http/1.1` 设置 `http1`，并去掉其 "not supported
yet"。在此之前 `akit validate` 也报告同样的错误（I25 发现它此前并未报告）。

## A169 akio 的服务端拒绝畸形请求

**状态。** 前三部分已进入 akio 的 main（`0fc8f3a7`）并锁定；第四部分未实现。原定进入 akio main 之前做的 HTTP/2 请求路径同轮 A/B 在合并前没有做，作为后续补做（见[待审决策](decisions-pending.zh-CN.md)）。

**问题。** I25 的一致性测试套件（`crates/akit/tests/conformance.rs`）发现，akio 的服务端会把 RFC 规定为畸形的请求交给应用，
于是 akit 的代理把它们转发给 HTTP/1.1 上游：

1. HTTP/1：带两个 `Host` 字段的请求被正常处理（RFC 9112 第 3.2 节要求 400）。上游可能按另一个路由。
2. HTTP/2：含 NUL、CR 或 LF 的字段值，以及含 token 以外字节（空格、非 ASCII 字节）的字段名被接受（RFC 9113 第 8.2.1 节
   规定这样的请求是畸形的）。akio 的 HTTP/1 客户端写给上游时丢掉了 CR 和 LF，但写出了 NUL。
3. HTTP/3：同上（RFC 9114 第 4.2 节）。
4. HTTP/1 的流式 body：请求已分派后出现错误的 chunk 大小时，连接被关闭而不作应答；fit 以 400 应答（RFC 9112："SHOULD
   respond with a 400"）。

**证据。** 在 akio `dad77a7a`：`Session::on_head` 只用一个 bool 记录 `host`；`h2.rs` 的 `build_request` 和 trailer
解码只检查名字是否含大写字母，不检查值；akio-h3 的 `header_list` 也一样；`Session` 的 `State::Stream` 在 `ChunkDecoder`
出错时直接关闭。

**实现（第 1–3 部分）。** `Session::on_head` 统计 `Host` 字段数，任何版本中多于一个都以 400 应答。HTTP/2 的请求和 trailer
字段：普通字段名只能含 0x21–0x40 和 0x5B–0x7E 范围内除 `:` 以外的字节，每个值（伪首部字段的值也算）不能含 NUL、CR 或 LF，
否则以 `PROTOCOL_ERROR` 重置该流。akio-h3 的请求字段同样处理。

**建议（第 4 部分）。** 流式请求 body 的分帧在响应尚未写出任何内容之前出错时，以 400 应答并关闭连接，并告知 handler 其请求已
离开（A38 的 `on_gone`），使它放弃对上游的交换。

**akit 如何使用。** 锁定之后，akit-proxy 的临时措施（`headers::outgoing` 中的 `Refused::BadFieldValue` 和
`Refused::TwoHosts`，在复制字段的循环中以 400 应答）可以像 fit 对字段名的检查那样作为纵深防御保留，也可以去掉；有了第 4 部分，
一致性测试中错误 chunk 大小的用例将像 fit 一样期望 400。

## A171 客户端请求结束时取消其定时器任务

**状态。** 已进入 akio 的 main（`0fc8f3a7`）并锁定，与 main 上防 panic 的定时器线程合在一起。原定进入 akio main 之前做的同轮 A/B 在合并前没有做，作为后续补做（见[待审决策](decisions-pending.zh-CN.md)）。

**问题。** I25 的第一次运行测得 akit 的代理在每秒 23 万请求时峰值内存为 1.8 GiB（fit 28–73 MiB，nginx 约 200 MiB）。
无论连接池的上限如何，内存每个请求增长约 240 字节，负载结束后也不回落：`akio_http::timer::after` 为每个带
`timeout` 的客户端请求（`Client::request`）以及每个 h2 流的超时和 header、idle 检查（`H2Client`）在唯一的定时器线程上
排入一个装箱任务，这个任务一直留到延迟过去，并通过其 `Weak` 保留请求的 `Exchange` 内存（对 h2 请求则保留其回调和流
控制）。按 fit 的 60 秒路由超时，就是一分钟的请求，在这个速率下约 1400 万个；按 akit 对一次交换的默认上限 1 小时，
就是一小时的请求。这个队列也是无界的（规则 11）。

**证据。** 在 akio `dad77a7a`：`timer.rs` 只有 `after`，没有取消的办法；`client.rs` 的 exchange 为每个请求安排
`give_up(GaveUp::Timeout)`；`h2client.rs` 为每个请求和每个流的阶段安排任务。在基准主机上，`9d9321e` 的 akit 代理到
本地后端，wrk 用 256 个连接压 10 秒：锁定的 akio 下，其 RSS 在 2–10 秒依次为 104、198、306、437、518 MiB，负载后
停在 525 MiB；带 A171 时始终为 17–18 MiB，每秒 24.6 万请求，对比 23.8 万。

**实现。** `timer::after` 返回一个 key，`timer::cancel(key)` 立即丢弃该任务；`Exchange` 在被丢弃时取消其超时任务，
h2 流的控制取消其待执行的检查和流式请求的超时，完整的 h2 请求在回调运行时取消其超时。已取消任务的堆条目在数量超过
存活任务后（超过 4096 时）被清理。

**akit 如何使用。** 无需改动；akit 的代理、forward auth、镜像和健康探测都通过 akio 带超时的客户端发送，锁定之后不再
按请求保留内存。在此之前，akit 的代理在负载下会保留其路由超时窗口内的请求。

## A172 server name 为 IP 地址的 ClientHello

**状态。** 已进入 akio 的 main（`0fc8f3a7`）并锁定。

**问题。** fit 的基准 harness 用 wrk 对 `https://127.0.0.1:8443/` 施加 HTTPS/1.1 负载。wrk（OpenSSL）即使在 URL
的主机是 IP 地址时也把它放进 ClientHello 的 `server_name`，而 RFC 6066 不允许这样做。akio-tls 的服务端以
`decode_error` 告警回应这样的 ClientHello，因此所有请求都失败了：I25 的第一次运行中，akit 在每个场景的 HTTPS/1.1
上都是每秒 0 请求（各约 200 万次连接错误），而 Go、OpenSSL 和 nginx 的服务端——因此 fit、nginx 和 Caddy——都把这样的
名字视为没有名字。末尾带点的主机名也以同样方式失败。

**证据。** 在 akio `dad77a7a`：`proto/msgs.rs` 的 `parse_host_name` 拒绝能解析为 `IpAddr` 或以 `.` 结尾的名字，
其单元测试固定了这一行为。`openssl s_client -servername 127.0.0.1` 得到告警 50；用 `-servername localhost`，
以及 wrk 访问 `https://localhost:...` 时，akit 正常应答。

**实现。** 作为 server name 的 IP 字面量被视为没有名字（握手继续，选用默认证书，`server_name()` 为 `None`）；
末尾的点被去掉；空名字或非 ASCII 名字仍使握手失败。

**akit 如何使用。** 无需改动：没有 SNI 时 akit 的证书选择本来就回退到默认证书。锁定之后，harness 的 HTTPS/1.1
场景就能测到 akit。

**I72 起已使用**（`crates/akit-plugin/src/response.rs`）：如上，只是上下文在最后一次调用中关闭（done、log、delete），
或者在响应的钩子被丢弃时由排队的任务关闭，而不是从 `on_end` 中关闭。

## A170 连接的 TCP 计数，以及先写数据再拼接

**状态。** 已在 akio 分支 `claude/akit-open-requests` 上实现（`22bc4402`，akio 的 ADR-156）；akit 已使用，尚未移动锁定。`akio::ebpf::{Relay::tunnel, Tunnel, TunnelSide, conn_byte_counts, ByteCounts::unread, ByteCounts::consumed, SpliceError}` 以及 akio-mux 的 `ProxyHeader::wire_len`。akit-l4 用 `Relay::tunnel` 拼接（`first` 中拼接未写出的部分按 `SpliceError::written` 经引擎发送），并用 `Tunnel::moved`（空闲超时，由服务的扫描读取）、`Tunnel::close_after_forward`（一侧结束，在 akio-ebpf 的排空线程上）和 `Tunnel::late_payload` 跟踪已拼接的连接；`Conn::inner`、akit 自己的计数和它在 akio 定时器上的排空都已去掉。以监听器读取的 PROXY 头开始的连接也会被拼接：隧道的基准计数包含了用户态读取的字节。[决策 010](decisions/010-sockmap-relay.zh-CN.md) 已相应更新。测试：akit-listener 的 `sockmap`，在 Linux 上以 root 运行（`client_proxy_header_spliced` 现在期望拼接）。

**问题。** `tcp` 服务在上游连接打开后用 `akio::ebpf::Relay` 拼接每个连接。已拼接连接的字节不会到达它的处理器，因此
akit 读取套接字的计数（`akio::ebpf::byte_counts`）来判断空闲超时，并且只在内核把一侧收到的数据都转发完之后才关闭另一侧。
`byte_counts` 接受 `&std::net::TcpStream`；需要先写数据的拼接（服务的 PROXY 头、akit 为选择服务而读取的 ClientHello）
要用 `Relay::splice_inner_with`，它接受 `&ConnInner`；从 `Conn<H>` 到这两者的唯一途径是 `Conn::inner`，它在 akio 的
文档中被隐藏，用途是 akio 自己的协议 crate。为 `CONNECT` 隧道做同样事情的 akio-socks 把它的拼接控制（`SpliceCtl` 及其
排空线程）保持为私有。此外，为了知道内核为一侧转发了多少字节，akit 统计用户态从客户端读取的字节；akio-mux 的
`ProxyProtocol` 读取的 PROXY 头被消耗掉了，却没有说明它有多长，所以 akit 对这样的连接在用户态转发。

**证据。** 在 `dad77a7a`：`crates/akio-ebpf/src/relay.rs` 有 `byte_counts(&TcpStream)` 和
`Relay::splice_inner_with(&ConnInner, &ConnInner, ..)`；`crates/akio-core/src/conn.rs` 在 `Conn` 上有
`#[doc(hidden)] pub fn inner(&self) -> &Arc<ConnInner>`；`akio` 没有重新导出 `ConnInner`；
`crates/akio-mux/src/proxy.rs` 跳过 `skip` 字节后移交连接，却没有记录 `skip`。

**建议的 API。** `Conn::byte_counts() -> io::Result<ByteCounts>`（或 `ebpf::conn_byte_counts(&Conn<H>)`），
并给 `ByteCounts` 增加 `unread`（`SIOCINQ`），这样代理可以把拼接时的基准取为 `received - unread`，而不必统计用户态读了
多少；`Relay::splice_conns_with(&Conn<A>, &Conn<B>, first: &[u8])`，在转发的字节之前把 `first` 写到 `b` 的套接字，
并返回两侧的基准计数；以及 akio-mux 附加的 PROXY 头旁边给出它在线上的长度（`ProxyHeader::wire_len`）。更好的做法是把
akio-socks 的拼接隧道（计数、空闲探测、关闭时的排空）作为公开类型放进 akio-ebpf。

**akit 的用法。** akit-l4 的 `sockmap` 模块改用这些 API，不再使用 `Conn::inner`，并且对带 `proxy_protocol` 的监听器的
连接也进行拼接。

## A180 让 akio-wasm 的调用更便宜，并与 wazero 对比测量（akio 的 W5）

**完成。** 已进入 akio 的 main（`077a6710`）并锁定：fit 的 Go `headers` guest 的一次调用在 gpu51 上从 9,089 ns 降到 5,068 ns（wazero 编译器 3,520 ns），见 akio 的 docs/BENCHMARKS。akit 的 `wasm` 场景待基准任务重新测量。

**状态。** 由 I76 提出（2026-11-25），给出 akio 的 W5（ADR-125 第 8 节，"对照 fit（wazero）的性能优化"，在 akio 的
开发计划中仍未完成）的第一批数字。akit 中没有任何东西等待它：开销有界且已测量，M5 的标准成立。

**问题。** 一个请求经过 `wasm` 中间件，在 akit 中的开销约为同一个 `.wasm` 在 fit 中的两倍。fit 在 wazero 的编译器上运行
guest；akit 在 akio-wasm 的解释器上运行（没有 `unsafe`，所以没有编译器），插件占了 akit 处理这个请求的大部分开销。

**证据。** [M5 报告](../bench/results/m5-report-2026-11-25.zh-CN.md#修改头部的-wasm-插件)：fit 自己修改头部的测试插件
（`plugin/wasm/testdata/headers`，Go 的 `wasip1` guest，gzip 后 1.2 MB），固定响应位于使用默认值（7 个实例，队列 1,024）
的 `wasm` 中间件之后，在基准测试主机上用 fitbench，256 条 HTTP/1.1 连接。akit：每秒 312,679 个请求，每个 22.25 µs
CPU，同一容器中不带插件时每秒 831,888 个、每个 7.52 µs，所以插件每个请求 14.7 µs。fit：每秒 452,353 个、每个 14.92 µs，
对比 785,657 个、8.15 µs，即 6.8 µs。带插件时 akit 的内存峰值 81 MiB，是 fit 的 235 MiB 的三分之一。akit 的 14.7 µs 由什么
组成（交给池再交回、复制请求、guest 自己的指令、宿主调用）还没有分开测量。

**建议的 API。** 无新 API：W5 对 akio-wasm 解释器和 `InstancePool` 的优化，先分开测量（实例上单独一次 guest 调用，对照
wazero 的解释器和编译器，如 fit 的 `BenchmarkGuestCall`；池的交接与唤醒），再处理剖析指出的部分：分派循环、每个基本块
的预算检查、宿主调用的参数传递、内存边界检查；以及让进入 Go `wasip1` guest
的导出函数变得更便宜的办法。

**akit 如何使用。** 原样使用：`akit-plugin` 在 `akio_wasm::InstancePool` 上运行每个 guest；调用变便宜后 akit 无需改动，
用 `bench/run.sh -servers akit-wasm,fit-wasm -scenarios fixed,wasm` 重新测量。

## A200 按 RFC 9112 的要求处理 absolute-form 请求目标

**完成。** 已进入 akio 的 main（`077a6710`，akio 的 ADR-177）并锁定：akio 以 origin-form 给出 absolute-form 目标，用目标的主机替换 `Host`，`Request::raw_target()` 给出原样的目标。akit-listener 的临时改写已删除，访问日志写 `raw_target()`。与 fit 的一处差异：主机为空的 http URI（`http:///x`）由 akio 回答 400（RFC 9110 第 4.2.1 节），fit 按 `Host` 字段路由它（[待审决定](decisions-pending.zh-CN.md)第 15 行）。

**状态。** 由 I77 提出（2026-11-26）。在此之前 akit-listener 改写这样的请求，这是一个临时方案，记录在
[进度](progress.zh-CN.md)中。

**问题。** HTTP/1.1 服务器必须接受 absolute-form 的请求目标（`GET http://a.example/admin/x HTTP/1.1`），并且作为源服务器，
以目标的 authority 作为请求的主机，忽略 `Host`（RFC 9112 第 3.2.2 节）；Go 的服务器就是这样做的（`r.URL.Path` 是
`/admin/x`，`r.Host` 是 `a.example`），所以 fit 按其路径为这样的请求选择路由。akio 的 HTTP/1 服务器接受这个目标并把它
原样保留：`Request::path()` 是 `http://a.example/admin/x`，`Host` 仍是该字段的值。按 `path()` 路由的路由器（akit 的或
akio-http 自己的）认为请求不属于任何它知道的路径，而把 origin-form 发给上游的代理（akit 的代理就是这样做的，也必须这样
做）会请求 `/admin/x`：fuzz 发现，这样写的请求绕过了保护 `/admin/*` 的路由，经由兜底路由到达了上游。

**证据。** 在 `dad77a7a`（以及 `111004f8`）：`crates/akio-http/src/message.rs` 中 `Request::path()` 是目标中 `?`
之前的部分；`crates/akio-http/src/parse.rs` 原样复制请求行中的目标（`new_target`）。在临时方案之前，akit 的测试
`path_confusion`（`crates/akit-listener/tests/listeners.rs`）对 `GET http://a/admin/secret` 由兜底路由作答（200）。

**建议的 API。** HTTP/1 服务器把 absolute-form 目标拆开：`Request` 的 `target` 为 origin-form（`/admin/x?q`），主机为目标的
authority（去掉用户信息），设置为 `Host`，或由 `Request::authority()` 给出并优先于 `Host`；需要时为日志保留 absolute-form
（`Request::raw_target()`）。authority-form 的目标只留给 `CONNECT`。

**akit 的用法。** 去掉 akit-listener 的 `absolute_form` 改写（在 `Dispatcher::call` 和 `body_mode` 中）；路由、代理、缓存键和
访问日志按 akio 给出的请求读取。

## A214 所有连接合计排队字节的预算

**状态。** 已在 akio 分支 `claude/i79b-akio` 上实现（I79b，2026-11-26），尚未进入 akio 的 main：`Config::max_pending_bytes`（akio 的
ADR-172；一个监视线程每 1–10 毫秒汇总各 I/O 线程的队列 gauge，连接通过 `ConnInner::read_held` 暂停，并经由各自的事件循环唤醒；
`LoopCounters::budget_pauses`、`Telemetry::pending_bytes`），akio 的 docs/BENCHMARKS 中有同轮 A/B。akio 没有把内存份额换算成
字节的辅助函数：由 akit 读取（决定 032）。akit 的 I79b 分支把 `limits.max_pending_bytes` 映射到它上面；锁定版本更新之前，akit
的 main 仍拒绝该字段。

**问题。** fit 的 `limits.max_pending_bytes` 约束所有连接中等待客户端取走的响应字节总量：超出时每个连接都停止读取，直到有一些被取走
（默认是 fit 可用内存的 "50%"，可以是字节数或比例；对应 fib 的 `Config.MaxPendingBytes`）。它使许多慢客户端合起来不能占用每个连接
水位所允许的全部内存：100,000 个连接、每个 256 KiB 的水位，最多可排队 25 GiB。

**证据。** 在 akio `dad77a7a`（以及 `main` 的 `111004f8`），`akio_core::Config` 有 `write_high_watermark`（按连接暂停读取）和
`max_queued_bytes`（按连接拒绝发送），遥测也汇总了排队的字节（`queued_bytes`），但没有任何东西按这个总和暂停读取。akio 的路线图在
背压下列出了“引擎级的 `max_pending_bytes`”，开发计划也勾选了它，但代码中没有这个名字或含义的设置。akit 无法在其上自行实现：那需要
从拥有这些连接的 I/O 线程之外暂停每个连接的读取，这是 akio 的职责（规则 21）。

**建议的 API。** `Config::max_pending_bytes: Option<usize>`（默认 `None`，可在运行时重载）：当引擎所有连接排队的字节总数达到或
超过它时，每个连接在当前这次读取之后暂停读取，就像水位暂停单个连接那样；总数回落到比如四分之三以下时恢复。在水位的计数
（`backpressure`）旁边增加一个由它引起的暂停计数，以便 akit 的 `akit_reads_paused_total{reason="budget"}` 报告它；再提供一个把内存
比例换算为字节的辅助函数（机器的内存，或更低的 cgroup 限制），或由 akit 自己换算。

**akit 将如何使用。** `akit-listener` 的 `engine_settings` 在启动时按 `limits.max_pending_bytes` 设置它（字节数，或内存比例，默认
"50%"，读不到内存时 256 MiB），与 fit 相同；`supported.txt` 标记该字段，`make v1-bless` 标记这项增加，门禁中的 `limits` 和 `proxy`
示例变为有效。

## A215 只计入被接受连接的连接上限

**状态。** 已在 akio 分支 `claude/i79b-akio` 上实现（I79b，2026-11-26），尚未进入 akio 的 main：`Config::max_accepted_connections`（akio 的
ADR-173），基于 A30 的 `Telemetry::open_accepted` 计数器。akit 的 I79b 分支用 `limits.max_conns` 设置它以代替
`max_connections`，参考文档中的说明已删除；锁定版本更新之前，akit 的 main 仍使用 `max_connections`。

**问题。** fit 的 `limits.max_conns` 约束“监听器同时保持打开的客户端连接，所有监听器合计”。akit 的上游连接池在为监听器服务的同一个
引擎上拨号，所以使用 akio 的上限时，繁忙代理的上游连接会占用客户端的名额：在默认的 100,000 下，若有 30,000 个上游连接打开，第
70,001 个客户端就会被拒绝。

**证据。** 在 akio `dad77a7a`，`Config::max_connections` 的计数是“引擎范围的，包括拨出的连接和 UDP 对端”，虽然超出时只关闭新接受的连接。

**建议的 API。** `Config::max_accepted_connections: usize`（默认 0，即不限制；与 `max_connections` 一样可在运行时重载）：引擎各监听器
接受的 TCP 连接超过它时，新连接在 `accept` 之后立即关闭并计为 `rejected`，与引擎拨出多少连接无关。

**akit 将如何使用。** `engine_settings` 用 `limits.max_conns` 设置它，取代 `max_connections`，参考文档中关于 `limits.max_conns` 的说明随之删除。

## A220 UDP 和数据报监听器上的 accept 过滤器

**完成。** 已进入 akio 的 main（`9e21ada7`，akio 的 ADR-178）并锁定：UDP 监听器上的 `Listener::filter`、`Engine::bind_udp_filtered`、`UdpBinding::set_filter`，以及 akio-quic 的服务器在 Initial 包建立连接之前再次询问它。akit-listener 给监听器的 UDP 套接字（HTTP/3 的，或 `udp` 服务的）设置其对端所遵循的策略，每次重载在保留的套接字上重新设置；HTTP/3 分发器的检查（`Dispatcher::unfiltered`）和 `udp` 会话打开时的检查已删除，隧道 hub 的 QUIC 监听器也在过滤器处拒绝。

**状态。** 由 I85 提出（2026-11-26）。在此之前，akit 在不需要它的地方先行拒绝，这一权宜实现记录在[开发进度](progress.zh-CN.md)中：
HTTP/3 请求由监听器的分发器回答 403（I85），`udp` 会话在打开时被关闭（I86）。

**问题。** fit 的访问控制列表在为被拒绝的 UDP 对端建立会话或 QUIC 连接之前就丢弃它的数据报（fib 的 `Binding.Filter`，fit 的 A73），
就像在 accept 时关闭被拒绝的 TCP 连接一样。akio 的 accept 过滤器（A3，ADR-099）只用于 TCP 监听器：在 UDP 或数据报监听器上
`Listener::filter` 会以 `InvalidInput` 使构建失败，`Engine::set_listener_filter` 回答 `Unsupported`。因此被拒绝客户端的 QUIC
握手会完整进行（它发送的每个 Initial 包都要做 TLS 工作），之后它的请求才被回答 403；被拒绝的 `udp` 客户端的每个数据报都会打开
一个连接，再由 akit 立即关闭。

**证据。** 在 akio `6bcd8ad6` 中，`Engine::swap_filter` 拒绝 `Tcp` 以外的任何 `Kind`（`crates/akio/src/lib.rs`），`Listener::filter`
的文档写明“epoll、kqueue 和 io_uring 上的 TCP 监听器”。

**建议的 API。** 同样的 `Fn(&SocketAddr) -> bool`，对尚无连接的对端的每个数据报询问：`Listener::udp` 上的 `Listener::filter`
（以及 `Engine::bind_udp` 绑定的监听器上，通过该调用或 `UdpBinding` 上的 `filter`），由 `Engine::set_listener_filter` 和
`UdpBinding::set_filter` 替换；被拒绝的数据报被丢弃并计入 `LoopCounters::filtered`，不记住该对端（这样策略变化立即生效，也不会随着
被拒绝的对端增多而增长，同 fit 在 I195 中的决定 7）。akio-quic 的服务器在连接的第一个 Initial 包上询问它。

**akit 将如何使用。** akit-listener 把监听器 TCP 一侧的访问策略也装到它的 UDP 一侧上，HTTP/3 分发器不再逐个检查请求
（`Dispatcher::unfiltered`），akit-l4 的 `udp` 会话不再在打开时检查。

## A225 对 akio 的密码学、TLS、HTTP 解析器和 WebAssembly 的外部安全审查

**状态。** 由 I80b 为威胁模型的 L15 提出（2026-11-26）。不是 API：是由 akio 委托或参与的审查。akit 中没有任何东西等待它；
akit 自己的外部审查（[审查范围](security/review-scope.zh-CN.md)）不包括 akio 的内部。

**问题。** akit 提供的每个连接都经过 akio 自己的 TLS 1.2/1.3（akio-tls）、X.509 验证（akio-x509）、密码学（akio-crypto）、
QUIC，以及 HTTP/1 和 HTTP/2 解析器（akio-http），每个 `wasm` 插件都经过 akio-wasm 的解释器。它们都不是经过广泛审查的库：
都是在 akio 中编写的，只经过 akio 的内部审查。

**证据。** akio 1.0 的检查：对协议解析器的模糊测试、cargo-audit 和 cargo-deny、unsafe 审查、Miri、loom、sanitizer，以及对
密码学的常数时间检查（akio 的 `docs/unsafe-review.md`、`docs/constant-time.md`）。[威胁模型](security/threat-model.zh-CN.md#已知的局限)
把缺少外部审查列为 L15；审查范围的 [akio](security/review-scope.zh-CN.md#akio) 一节建议在 akit 的 1.0 依赖它们之前进行审查。

**建议的 API。** 无。一次外部审查，顺序为：akio-crypto 和 akio-tls 连同 akio-x509（握手、记录层、证书和 CRL 验证、常数时间
路径），然后是 akio-http 的 HTTP/1 和 HTTP/2 解析器（请求走私、HPACK、流量控制），然后是 akio-wasm（校验、沙箱的边界）。
其发现按 akio 的安全策略在 akio 中修复，报告从 akio 的文档中链接。

**akit 将如何使用。** 锁定带有修复的 akio 提交（规则 22），关闭威胁模型的 L15，并从威胁模型和审查范围链接报告。

## A230 akio-crypto 中的 Argon2id

**完成。** 已进入 akio 的 main（`9e21ada7`，akio 的 ADR-179）并锁定：`kdf::argon2id`（RFC 9106，同 Go 的 `argon2.IDKey`）和 `hash::Blake2b`。akit-admin 的 `store` 用它派生 `fitstore` 文件的密钥（新 store 用 fit 的参数：时间 3、64 MiB、4 条 lane；读取的 store 用其头中的参数，在 fit 的限制之内），在控制面上进行；fit 写的 store 能在 akit 中打开，akit 写的也能在 fit 中打开（I93）。

**状态。** 由 I93 提出（2026-11-26）。I93（加密的 store）等待它：没有它就无法读取 fit 的 store 格式。

**问题。** fit 以自己的文件格式 `fitstore` 密封保存其配置（fit 的决定 027、`admin/store`），akit 要读写同样的文件，使 store 能在
fit 和 akit 之间迁移（`admin.store`、`akit store export` 和 `import`）。密钥由 store 的密码通过 Argon2id（RFC 9106）派生，使用文件头
中写明的时间、内存和线程数（fit 写入时间 3、64 MiB、4 线程，即 RFC 9106 的第二推荐设置，读取时最多接受时间 16、1 GiB）。
akio-crypto 有 HKDF 和 PBKDF2（`kdf`）、bcrypt，但没有 Argon2，也没有 Argon2 所依赖的 BLAKE2b。

**证据。** 在 akio `077a6710` 中：`crates/akio-crypto/src/kdf.rs` 有 `hkdf`、`hkdf_extract`、`hkdf_expand` 和 `pbkdf2_hmac`；akio
的代码中没有任何地方提到 Argon2 或 BLAKE2。fit 的 `admin/store/store.go` 调用 `golang.org/x/crypto/argon2` 的
`argon2.IDKey(password, salt, time, memoryKiB, threads, 32)`。

**建议的 API。** 在 `akio_crypto::kdf` 中：`argon2id(password: &[u8], salt: &[u8], time: u32, memory_kib: u32, lanes: u8,
out: &mut [u8]) -> Result<(), Error>`（Argon2 版本 0x13，RFC 9106，无密钥和关联数据，同 Go 的 `IDKey`），检查 RFC 9106 的边界
（盐至少 8 字节、每个 lane 至少 8 KiB 内存、`time` 至少为 1），出错时返回错误而非 panic；内存一次性、可失败地分配，使过大的
`memory_kib` 成为错误而不是中止；各 lane 依次或在线程上计算，结果相同。同时提供 BLAKE2b（RFC 7693），即 `hash::Blake2b`
（可变输出长度，Argon2 的 H' 需要）。用 RFC 9106 的测试向量和 Go 的 `argon2.IDKey` 在 fit 参数下的输出测试，读取密码的部分为常数时间。

**akit 将如何使用。** akit-admin 的 `store` 在启动时于控制线程上派生一次 store 的密钥（不到一秒、64 MiB，从不在 I/O 线程上），
派生前按 fit 的边界检查文件头中的参数；发给 Admin API 的导入文件在派生任何东西之前被限制在 fit 代价的两倍以内，同 fit 的 `Unseal`。

## A231 akio-crypto 中的 XChaCha20-Poly1305

**完成。** 已进入 akio 的 main（`9e21ada7`，akio 的 ADR-179）并锁定：`chacha::XChaCha20Poly1305` 和 `chacha::hchacha20`，同 Go 的 `chacha20poly1305.NewX`。akit-admin 的 `store` 每次写入用新的随机 nonce 密封，59 字节的头作为附加数据（I93）。

**状态。** 由 I93 与 A230 一起提出（2026-11-26）。I93 等待它。

**问题。** `fitstore` 用 XChaCha20-Poly1305 密封其内容（24 字节的 nonce，每次写入随机生成，59 字节的文件头作为附加数据）。
akio-crypto 有 12 字节 nonce 的 ChaCha20-Poly1305（RFC 8439，`chacha::ChaCha20Poly1305`），但没有扩展 nonce 的构造
（先 HChaCha20 再 ChaCha20-Poly1305），因此既不能打开也不能写入 fit 的 store。

**证据。** 在 akio `077a6710` 中：`crates/akio-crypto/src/chacha/mod.rs` 有 `NONCE_LEN = 12`、`ChaCha20`、`Poly1305` 和
`ChaCha20Poly1305`，没有 HChaCha20 或 XChaCha20。fit 的 store 调用 `golang.org/x/crypto/chacha20poly1305` 的 `chacha20poly1305.NewX(key)`。

**建议的 API。** `chacha::hchacha20(key: &[u8; 32], nonce: &[u8; 16]) -> [u8; 32]`，以及 `chacha::XChaCha20Poly1305`：
`new(&[u8; 32])`、`XNONCE_LEN = 24`，和 `ChaCha20Poly1305` 相同的 `encrypt`、`decrypt` 及原地方法（子密钥由 HChaCha20 对 nonce
前 16 字节计算，内部 nonce 为四个零字节加其后 8 字节），同 draft-irtf-cfrg-xchacha 和 Go 的 `NewX`。用该草案的测试向量、
Wycheproof 的 `xchacha20_poly1305_test.json` 和 Go 的输出测试。

**akit 将如何使用。** akit-admin 的 `store` 用 A230 派生的密钥打开 store，以文件头作为附加数据，每次写入用新的随机 nonce
（`akio_crypto::rand`）密封，同 fit 的 `Store.seal`。

## A232 由处理函数设置 HTTP 连接的空闲超时并关闭它，以及已接受连接的表

**完成。** 已进入 akio 的 main（`9e21ada7`，akio 的 ADR-180）并锁定：`ConnHandle`（`close`、`close_at`、`close_after`、`cancel_close`、`set_idle_timeout`）、`Listener::on_accept` 和 `on_close`，以及 akio-http 的 `Context::connection()`。控制台在其上实现 fit 的规则：没有有效会话的连接在 accept 5 秒后关闭（此时正在处理的请求在其后同样长的时间内得到回答并带上 `Connection: close`），有会话的连接在两次请求之间保留 2 分钟，超过 `max_conns` 时为新连接关闭占用最多的客户端最旧的未认证连接（`console::slots`，即 fit 的 `login.Slots`）。权宜实现（对没有有效会话的请求的回答关闭其连接）已删除。Admin API 仍在 accept 时按 `max_conns` 限制：fit 的 Admin API 对没有令牌的连接的规则尚未移植。

**状态。** 由 I90 提出（2026-11-26）。没有它控制台也能工作；在此之前，它的连接像 Admin API 的那样受限（一个权宜实现，
记录在[开发进度](progress.zh-CN.md)中）。

**问题。** fit 的控制台（以及自 fit 的 I161 起它的 Admin API）限制未登录客户端的连接：连接在被接受 5 秒后关闭，不论它发送
什么，直到带有效会话的请求到来；此后两次请求之间保持 2 分钟，会话结束时重新回到 5 秒规则。`max_conns` 个连接都已打开时，
新连接会关闭持有未登录连接最多的客户端（回环地址算作一个客户端）最旧的未登录连接，并为已登录的连接保留四分之一的名额，
而不是拒绝新连接。这样，未登录的客户端占不住控制台不多的连接，不断重连的攻击者也挡不住运维人员。akio-http 的服务器对所有
连接一视同仁地使用 `HttpConfig` 的超时（请求头、请求体、keep-alive），处理函数也拿不到自己的连接：既不能改变它的空闲超时，
也不能稍后关闭它；也没有任何东西把每个被接受的连接告诉应用，让应用选择关闭哪一个。

**证据。** 在 akio `077a6710` 中：akio-core 的 `Conn` 有 `set_idle_timeout` 和 `close`，但 akio-http 的 `Context` 两者都不提供
（没有 `conn()` 访问器）；`Listener::filter`（A3）只看到对端地址，并回答是或否。

**建议的 API。** `Context::connection(&self) -> ConnHandle`，一个可廉价克隆、可在任何线程使用的句柄，带
`set_idle_timeout(Option<Duration>)`、`close()` 和 `id()`；以及一个 `Listener::on_accept(Fn(ConnHandle, SocketAddr))` 钩子（或把句柄
交给过滤器），使应用能维护自己的已打开连接表并关闭它选中的那个。在 accept 时设置、由处理函数取消的截止时间
（`ConnHandle::close_at(Instant)`）可以不用应用自己的计时器就实现 5 秒规则。

**akit 将如何使用。** 控制台（以及 Admin API，同 fit 的 I161）维护其连接表：每个连接在 accept 后 5 秒关闭，除非带有效会话的请求
取消它；有效会话把空闲时间设为 2 分钟；超过 `max_conns` 时，关闭持有最多未登录连接的客户端最旧的未登录连接以腾出位置。

## A233 关闭终端回显以读取密码

**完成。** 已进入 akio 的 main（`9e21ada7`）并锁定：akio-sys 的 `terminal::no_echo`、`terminal::raw` 和 `echo_enabled`，以及恢复原模式的 `TerminalGuard`。`akit hash-password` 以原始模式读取在终端输入的密码，每个字符显示一个 `*`，同 fit 的 `readMasked`（处理退格、Ctrl-U，丢弃转义序列，Ctrl-C 和 Ctrl-D 中断）；关于密码会被显示的说明已删除。从管道读取时仍读第一行。

**状态。** 由 I89 提出（2026-11-26）。没有它 `akit hash-password` 也能工作：从终端输入时密码会按输入原样显示，提示中说明这一点
以及如何隐藏（一个权宜实现，记录在[开发进度](progress.zh-CN.md)中）。

**问题。** `fit hash-password` 以原始模式、无回显地从终端读取密码，每个字符显示一个 `*`（golang.org/x/term 的 `MakeRaw`）。
这需要 `tcgetattr` 和 `tcsetattr`，它们需要 akit 禁止的 `unsafe`（libc）；akio-sys 没有终端相关的调用。

**证据。** 在 akio `077a6710` 中，`crates/akio-sys/src/process.rs` 有 `allowed_cpus`、`pin_current_thread`、`signal_pipe` 和 `kill`；
akio-sys 中没有任何地方提到 `termios`。

**建议的 API。** 在 akio-sys 中：`terminal::raw(fd: BorrowedFd<'_>) -> io::Result<RawGuard>`（或 `no_echo`），把终端置于原始模式
（或关闭 `ECHO` 和 `ICANON`），在 guard 被丢弃时恢复，对不是终端的描述符返回错误。

**akit 将如何使用。** `akit hash-password` 像 fit 那样在关闭回显的情况下从终端读取密码，每个字符写一个 `*`，关于密码被显示的说明随之去掉。

## A234 单个连接自己的发送队列上限

**完成。** 已进入 akio 的 main（`6151f5c5`，akio 的 ADR-181）并锁定：`Conn::set_max_queued_bytes`（以及 `ConnInner` 的，和 akio-ws 的 `WsSender::set_max_queued_bytes`）。每条隧道链路的 wire 在链路建立时以 fit 的 `LinkQueue`（`akit_tunnel::msg::LINK_QUEUE`，64 个 4 MiB 窗口加 4 MiB 控制消息余量）为上限（`Wire::set_max_queued`）；8 MiB 高水位（`akit_tunnel::link::HIGH_WATER`、`Link::congested`、`Link::when_drained`）及其对隧道端和 hub 另一侧链路的压制已删除，隧道只由各自的窗口调节，同 fit。QUIC 链路的流缓冲和其 wire 的溢出队列合起来同样是 `LinkQueue`。

**状态。** 由 I101 提出（2026-11-27）。没有工作在等待它：在此之前隧道链路用自己的高水位调节喂给它的一方（记录在
[进度](progress.zh-CN.md)中的临时做法）。

**问题。** fit 把每条隧道链路的发送队列上限提高到其隧道可能在途的量：64 条隧道各 4 MiB 的窗口加上控制消息的余量
（`proto.LinkQueue`，约 260 MiB，fib 的 `SetQueueLimit`），使链路永远不会让其隧道窗口允许的发送失败。akio 对一个引擎的所有
连接只有一个上限 `Config::max_queued_bytes`，akit 用 `limits.max_write_queue_bytes`（默认 32 MiB）设置它：网关的客户端和隧道
链路共用它，超过它的链路发送失败并关闭。LLM mesh 的链路（I104）承载每个 256 KiB 窗口的流，最多 `limits.max_inflight` 条，
也会遇到同样的上限。

**证据。** 在 akio `077a6710` 中，`akio-core/src/config.rs` 有 `max_queued_bytes`（默认 64 MiB），`ConnInner::send` 超过它时以
`Overloaded` 失败；`Conn` 和 `ConnInner` 都没有设置单个连接上限的方法。

**建议的 API。** `Conn::set_max_queued_bytes(&self, n: Option<usize>)`（以及 `ConnInner` 上的同名方法）：用该连接自己的上限
代替引擎的，`None` 恢复为引擎的；从下一次发送起生效。

**akit 如何使用。** 隧道链路的连接取 fit 的 `LinkQueue`，去掉其 8 MiB 高水位（`akit_tunnel::link::HIGH_WATER`），使其隧道只由
窗口调节，与 fit 相同；LLM 链路取其流的窗口乘以 `max_inflight`。

## A235 akio-tls 客户端中固定的服务器证书

**完成。** 已进入 akio 的 main（`6151f5c5`，akio 的 ADR-182）并锁定：`ClientConfigBuilder::pin_sha256`，由该配置构建的 akio-quic 客户端同样检查。隧道的 TLS 和 QUIC 链路把 pin 交给客户端配置并立即启动：不匹配的证书使握手失败，链路在此期间发送的内容不会发出。`crate::tls::when_handshaken` 及其在 akio 定时器线程上的轮询、`Link::deferred` 和 `Link::start`、QUIC 拨号方对叶证书的自行检查均已删除。

**状态。** 由 I102 提出（2026-11-27）。没有工作在等待它：在此之前隧道的 TLS 链路在握手完成之后、发送任何字节之前检查 pin
（记录在[进度](progress.zh-CN.md)中的临时做法）。

**问题。** fit 的隧道和 LLM mesh 在握手中按 SHA-256 检查 hub（或监听方）的自签名证书，代替证书链和名称（`certpin.Pinned`：
Go 的 `VerifyPeerCertificate` 配合 `InsecureSkipVerify`）：不匹配的证书使握手失败。akio-tls 的 `ClientConfigBuilder` 要么按根证书
检查证书链和名称，要么什么都不检查（`insecure_skip_verify`，但仍用叶证书的密钥检查服务器的 CertificateVerify）；它没有让调用方
选择证书的钩子，也没有握手完成时的回调。因此 akit 在 akio 的定时器线程上轮询 `tls_info` 直到握手完成，把叶证书与 pin 比较，
然后才启动链路：这是可靠的（签名证明了持有密钥），但它是轮询，而且本应失败的握手完成了。

**证据。** 在 akio `077a6710` 中，`akio-tls/src/config.rs` 的 `ClientConfigBuilder` 有 `roots`、`client_cert`、
`insecure_skip_verify` 等，`proto/client.rs` 的 `peer_certificate` 要么 `verify_chain`，要么在 `insecure` 下取 `leaf_key`。

**建议的 API。** `ClientConfigBuilder::pin_sha256(pins: Vec<[u8; 32]>)`：服务器的叶证书必须哈希为其中之一（常数时间比较）；
不检查证书链、名称和日期；否则握手以 `bad_certificate` 失败。akio-quic 的客户端（其 TLS 是 akio-tls 的）同样如此。

**akit 如何使用。** 隧道的 TLS 链路（以及 I102b 的 QUIC 链路）和 LLM mesh 的 `wss://` 链路（I104）把 pin 交给客户端配置并立即
启动链路，与 `ca_file` 时相同；`crate::tls::when_handshaken` 随之去掉。

## A236 压住 WebSocket 的读取、得知其发送队列排空、取得对端地址

**完成。** 已进入 akio 的 main（`6151f5c5`，akio 的 ADR-183）并锁定：`WsSender::hold_reads`、`on_drain`、`peer_addr`、`set_relayed` 和 `set_max_queued_bytes`，akio-ws 的客户端和 akio-http 的升级都有。隧道的 `ws://` 和 `wss://` 链路（I102c）基于它们：`akit_tunnel::ws::WsWire` 把链路的 `hold_reads`、`on_drain`、`queued`、`peer` 和 `set_max_queued` 映射到它们上，同 `ConnWire` 之于 TCP 连接，并把 WebSocket 的连接标为中继，同 fit 的 `prepareLink`。

**状态。** 由 I102c 提出（2026-11-27）。I102c（隧道的 `ws://` 和 `wss://` 链路）和 I104（LLM mesh，其链路是 WebSocket）在
等待它。

**问题。** 隧道链路和 LLM mesh 链路承载许多流，流的字节来自其他连接：链路的队列超过高水位时，喂给它的一方被压住，队列排空后
恢复；链路交付的数据写不出去时（慢服务、hub 另一侧拥塞的链路），压住链路自己的读取，让对端的窗口停住它（规则 8 和 9；fit 的
`transport.Conn` 在 WebSocket 链路上和 TCP 链路上一样有 `SetReadPaused` 和 `OnDrain`）。akio-ws 的 `WsSender` 只有
`queued_bytes`：无法停止读取 WebSocket，队列排空时没有回调，也没有对端地址（hub 按地址的限制和访问策略需要它）。在其上的链路
只能丢弃或轮询。

**证据。** 在 akio `077a6710`（以及 akio main 的 `88618b83`）中，`akio-ws/src/session.rs` 的 `WsSender` 有 `send_*`、`ping`、
`pong`、`close`、`subprotocol`、`is_open` 和 `queued_bytes`；`WsHandler` 有 `on_open`、`on_message`、`on_message_ref`、
`on_pong` 和 `on_close`；akio-ws 和 akio-http 的升级胶水（`Context::upgrade_websocket`）都不对底层连接调用 `hold_reads` 或
`on_drain`。

**建议的 API。** 在 `WsSender` 上：`hold_reads(&self, hold: bool)`（TCP 或 TLS 上的 WebSocket 用连接的，HTTP/2 或 HTTP/3 上的
用流的）、`on_drain(&self, f: impl FnOnce() + Send + 'static)`（队列为空时调用一次，如 `Conn::on_drain`）、
`peer_addr(&self) -> Option<SocketAddr>`，以及 `set_relayed(&self, bool)`（边读边写的中继需要它，如 `Conn::set_relayed`）。
或者 `WsHandler::on_drain(&mut self, ws: &WsSender)`，在超过水位的队列排空时调用。

**akit 如何使用。** WebSocket 链路的 `Wire`（`akit_tunnel::link::Wire`）把 `hold_reads`、`on_drain`、`queued` 和 `peer` 映射到
它们上，如 `ConnWire` 映射到 TCP 连接上那样；LLM mesh 的会话在某条流的读者慢过其窗口时压住链路的读取。

## A237 在线程局部变量的析构中调用 `Engine::wait` 也安全

**完成。** 已进入 akio 的 main（`6151f5c5`）并锁定：akio-pool 的线程局部变量用 `try_with` 读取，已销毁的视为“不是池线程”。`akit_observe::stop_client_engine` 重新在调用线程上关闭引擎并等待（I/O 线程上不等待）；为等待而启动的线程已删除。akit-listener 的 `acme_shared` 在 macOS 上通过。

**状态。** 2026-11-27 akit 移到 akio `9e21ada7` 时提出。在此之前，akit 的客户端引擎（OTLP 的、provider 的、共享 ACME 存储的）在为此
启动的线程上等待（`akit_observe::stop_client_engine`），这一权宜实现记录在[开发进度](progress.zh-CN.md)中。

**问题。** 自 `9e21ada7` 起，`Engine::wait` 先用 `Pool::is_current` 询问自己是否运行在引擎的池线程上，它用 `with` 读取 akio-pool 的
线程局部变量 `CURRENT`。线程退出时，其线程局部变量按不确定的顺序销毁；由另一个线程局部变量的析构函数丢弃的引擎（akit 的情况：
线程缓存的运行时图，其最后一个引用丢弃客户端引擎的所有者）会发现 `CURRENT` 已经销毁，`with` panic，而线程局部析构中的 panic 会使
进程中止。akit 的 `acme_shared` 测试在 macOS 上因此中止（`a_challenge_nobody_has_is_404`）；持有运行时图最后一个引用而退出的 I/O 线程
也可能如此。

**证据。** 在 akio `9e21ada7` 中：`crates/akio/src/lib.rs` 的 `Engine::wait` 调用 `self.pool.is_current()`；
`crates/akio-pool/src/lib.rs` 的 `Pool::is_current` 是 `CURRENT.with(...)`，`CURRENT` 是 `RefCell<Option<Weak<Pool>>>`（它有析构
函数，所以随线程销毁）。`timer::on_loop` 读取的是没有析构函数的 `Cell<u64>`，是安全的。

**建议的 API。** 不需要新 API：`Pool::is_current`（以及 `on_pool_thread`，和等待或 join 路上读取的任何线程局部变量）改用 `try_with`，
已销毁的线程局部变量视为“不是池线程”。

**akit 如何使用。** `stop_client_engine` 恢复为在调用线程上 `shutdown` 和 `wait`。

## A238 立即结束 WebSocket、丢弃已排队的数据

**完成。** 已进入 akio 的 main（`8a9601b9`，akio 的 ADR-184）并锁定：`WsSender::abort(&self)` 立即结束 WebSocket，不发关闭帧：丢弃已排队的数据，之后的发送以 `Closed` 失败，之后不再有消息到达处理器，两端的 `on_close` 都只收到一次 `Some(1006)`；TCP 或 TLS 上关闭连接（不发 `close_notify`），HTTP/2 上以 `CANCEL` 重置流，HTTP/3 上发 `RESET_STREAM` 和 `STOP_SENDING`（`H3_REQUEST_CANCELLED`）；可在任意线程、处理器的回调中调用，`close` 之后也可调用。akit 的临时方案已删除：`akit_tunnel::ws::WsWire::close`（失败的链路、踢掉、吊销的令牌、停止的角色）和被拒绝链路的 WebSocket 调用 abort，同 fit 的 `Abort`；hub 的控制台 socket 和 proxy 的 web 代理对拒绝的或失败的 WebSocket 调用 abort；LLM mesh 拨号方的强制关闭（对端失联或太慢）调用 abort，其 1 秒的关闭超时已删除。

**状态。** 由 I102c 提出（2026-11-27）。没有工作在等待它：在此之前 WebSocket 链路用 `WsSender::close` 关闭（记录在
[进度](progress.zh-CN.md)中的临时做法）。

**问题。** fit 的链路在失败时（无法解开的帧、违反协议）、hub 踢掉对端或其令牌被吊销时、角色停止时立即关闭并丢弃已排队的数据：
fit 的 WebSocket 传输调用 `Abort`。akio-ws 的 `WsSender` 只有 `close(code, reason)`，它把关闭帧排在已排队的数据之后（一条隧道
链路可能有 fit 的 `LinkQueue`，约 260 MiB），写出后关闭（服务端），或等对端应答或 `close_timeout` 到期后关闭（客户端）。于是
被踢掉或失败的 WebSocket 链路会继续发送已排队的数据，客户端还要等对端，而 TCP、TLS 或 QUIC 链路会立即关闭（`Conn::close`、
`Connection::close`）。

**证据。** 在 akio `6151f5c5`，`akio-ws/src/session.rs` 的 `WsSender` 有 `send_*`、`ping`、`pong`、`close`、`subprotocol`、
`is_open`、`queued_bytes`、`hold_reads`、`on_drain`、`peer_addr`、`set_relayed` 和 `set_max_queued_bytes`；`close_with` 发送关闭帧
并在其后关闭。

**建议的 API。** `WsSender::abort(&self)`：立即关闭传输（TCP 或 TLS 连接的 `close`；HTTP/2 或 HTTP/3 上重置流），丢弃已排队的
数据，不发关闭帧；`WsHandler::on_close` 以 1006 被告知。

**akit 如何使用。** `akit_tunnel::ws::WsWire::close`（失败的链路、踢掉、吊销的令牌、停止的角色）调用 abort，同 `ConnWire::close`
关闭 TCP 链路；LLM mesh 的链路（I104）同样。

## A247 进程的有效用户

**完成。** 已进入 akio 的 main（`a8171fda`）并锁定：`akio_sys::process::euid() -> u32`（`geteuid(2)`）。
`akit_llm::exec::is_root` 每次被问到时调用它；`init_euid` 以及它对 `/proc/self` 或 `id -u` 的读取已删除。

**状态。** 由 I108 提出（2026-11-27）。没有工作在等待它：LLM node 启动时在控制线程上读取一次，Linux 上取 `/proc/self` 的属主，
其他系统上运行 `id -u`（记录在[进度](progress.zh-CN.md)中的临时做法）。

**问题。** fit 的 node 只在不以 root 运行时（`os.Geteuid() != 0`）给需要 root 的命令和 GPU 设置加 `sudo -n` 前缀，其 GPU 状态也
说明是否为 root。Rust 标准库没有 `geteuid`，而 akit 不用 `unsafe`。

**证据。** 在 akio `6151f5c5` 上，`akio-sys` 的 `process` 模块有 `allowed_cpus`、`pin_current_thread`、`signal_pipe` 和 `kill`，
没有给出进程用户的函数。

**建议的 API。** `akio_sys::process::euid() -> u32`（`geteuid(2)`，不会失败）。

**akit 如何使用。** `akit_llm::exec::is_root` 调用它，`init_euid` 随之去掉。

## A248 向进程组发送信号

**完成。** 已进入 akio 的 main（`a8171fda`）并锁定：`akio_sys::process::kill_group(pgid, sig)`（`killpg(2)`；拒绝 0、1 和
超过 `i32::MAX` 的 pgid，返回 `EINVAL`；进程组为空时返回 `ESRCH`）以及 `process::SIGKILL`。`akit_llm::exec::Killer::kill`
在保证组长尚未被回收的锁内，从任意线程立即向进程组发送 SIGKILL；在池上运行的 `kill(1)` 已删除，`Killer` 和 `Jobs` 不再需要池。
`exec::output` 单独运行的命令也在自己的进程组中启动，超时时其子进程一并结束。

**状态。** 由 I108 提出（2026-11-27）。没有工作在等待它：作业的组长由 `akio_sys::process::kill` 发送 SIGKILL，组内其余进程由在
node 的池上运行的 `kill -KILL -- -<pgid>` 处理（记录在[进度](progress.zh-CN.md)中的临时做法）。

**问题。** fit 的 node 让每个作业在自己的进程组中运行，作业被取消或超时时杀掉整个进程组（`syscall.Kill(-pid, SIGKILL)`），
脚本的子进程也一并结束。`akio_sys::process::kill` 按设计拒绝非正的 pid。

**证据。** 在 akio `6151f5c5` 上，`akio-sys/src/process.rs` 的 `kill(pid, sig)` 写明拒绝进程组和“所有进程”。

**建议的 API。** `akio_sys::process::kill_group(pgid: u32, sig: i32) -> io::Result<()>`（`killpg(2)`），拒绝 0 和 1。

**akit 如何使用。** `akit_llm::exec::Killer::kill` 从任意线程立即向进程组发信号，不再在池上运行 `kill(1)`。

## A249 文件系统的大小与可用空间

**完成。** 已进入 akio 的 main（`a8171fda`）并锁定：`akio_sys::fs::space(path) -> io::Result<Space>`（`total`、`free`、
`available`，以字节计）。`akit_llm::hw` 在 Linux 上对 `/proc/mounts` 中 fit 所列类型的每个文件系统用它读取，在 node 的池上进行
（网络挂载上可能阻塞），同 fit 的 `syscall.Statfs`：取非 root 用户可用的空间；Linux 上不再运行 `df`。macOS 保留
`df -k -P -l`，同 fit。

**状态。** 由 I108 提出（2026-11-27）。没有工作在等待它：LLM node 在其池上用 `df -k -P` 读取磁盘（记录在
[进度](progress.zh-CN.md)中的临时做法）。

**问题。** fit 的 node 报告每个已挂载文件系统的大小与可用空间，Linux 上用 `syscall.Statfs` 读取。Rust 标准库没有 `statvfs`。

**证据。** 在 akio `6151f5c5` 上，`akio-sys` 没有绑定 `statfs` 或 `statvfs`。

**建议的 API。** `akio_sys::fs::space(path: &Path) -> io::Result<Space>`，带以字节计的 `total`、`free` 和 `available`
（`statvfs(3)`）。

**akit 如何使用。** `akit_llm::hw` 在 Linux 上的磁盘：`/proc/mounts` 中的文件系统逐个用它读取，与 fit 相同，不再运行 `df`。

## A245 QUIC 服务器的握手上限

**完成。** 已进入 akio 的 main（`8a9601b9`，akio 的 ADR-185）并锁定：`ServerConfig::handshake_timeout(Option<Duration>)`（默认 10 秒；握手未按时完成的服务端连接被悄悄丢弃，其处理器的 `on_close` 收到 `ConnectionError::TimedOut`）和 `ServerConfig::max_handshakes(usize)`（默认 8192；进行中的握手达到一半起，Initial 中没有有效 Retry 或 NEW_TOKEN 令牌的客户端收到 Retry；达到上限时，新客户端的 Initial 不作应答地丢弃，计入 `QuicServer::refused_connections`）。fit 让无效的 Retry 令牌进来，再以 `INVALID_TOKEN` 应答；akio 直接丢弃。hub 的 `quic` 监听器（I102d）采用 `tunnel.hub.quic` 的 `handshake_timeout` 和 `max_handshakes`（省略时为 fit 的 10 秒和 64）。

**状态。** 由 I102d 提出（2026-11-27）。

**问题。** fit 的 QUIC 监听器限制握手能占用的资源：`handshake_timeout`（10 秒）丢弃握手未按时完成的连接；`max_handshakes`
（64）限制进行中的握手：过半后，Initial 中没有有效令牌的客户端收到 Retry，使伪造地址发来的 Initial 至多占一半；全部占满后，新
客户端的 Initial 被丢弃（客户端会重发，等某个握手结束后进入）。akio-quic 的服务器只有 `max_connections` 和从固定的 4096 个进行中
握手起的 Retry，握手的时长除了空闲超时之外没有限制，而客户端的每个包都会刷新空闲超时。

**证据。** 在 akio `6151f5c5` 中：`akio-quic/src/types.rs` 的 `ServerConfig` 没有握手上限；`proto/endpoint.rs` 从
`RETRY_THRESHOLD`（4096）起以 Retry 应答。fit：`tunnel/internal/transport/quic/listen.go` 的 `admit`（达到 `max` 时丢弃，从
`max/2` 起 Retry）和 `conn.go` 的 `fq.Config.HandshakeTimeout`。

**建议的 API。** 在 `akio_quic::ServerConfig` 上：`handshake_timeout(Option<Duration>)` 和 `max_handshakes(usize)`。

**akit 如何使用。** `akit_tunnel::quic` 的 hub 监听器以
`.handshake_timeout(Some(TunnelHubQuic::handshake(q)))` 和 `.max_handshakes(TunnelHubQuic::handshakes(q))`（省略时为 fit 的
10 秒和 64）构建其 `ServerConfig`。握手之后连接等待链路的流的时间仍由 hub 自己的计时器限制，同 fit 的 `streamWait`。

## A256 akio-turn 的静态设置：中继端口范围、共享的 nonce 密钥、流的最大消息

**完成。** 已进入 akio 的 main 并锁定（自 `d8d51f61` 起，akio 的 ADR-186）：`TurnConfig::relay_ports`、`nonce_secret`、`max_stream_message`。

**状态。** 由 I111 提出（2026-11-27）。TURN 角色在运行时拒绝 `port_min` 和 `port_max`（`akit validate` 接受它们），
并在服务器启动时说明 `nonce_secret` 和 `max_stream_message` 不生效（决定 039）。

**问题。** fit 的 `webrtc.turn` 把中继套接字绑定在 `port_min`..`port_max` 内，即服务器前面的防火墙放行的范围
（fit-examples 的 `webrtc-turn` 设为 49152-49999）；用 `nonce_secret` 生成 nonce，使同一负载均衡器后面的服务器能互相接受；
并用 `max_stream_message`（默认 8 KiB，至少 2048）限制 TCP 或 TLS 客户端的连接为尚不完整的消息缓冲多少。akio-turn 的
`TurnServer` 把每个中继绑定在 `relay_ip` 的端口 0 上，用自己的随机字节作 nonce 密钥，并按最大 64 KiB 为流消息分帧。

**证据。** 在 akio `8a9601b9`（以及 `a8171fda`）中：`akio-turn/src/core.rs` 的 `TurnConfig` 没有端口范围，`Shared::new`
用 `fill_random` 填充 `nonce_key`，`framing.rs` 的 `MAX_FRAME` 为 `HEADER_LEN + 0xfffc`；环境的 `open_relay` 被要求
`relay_ip:0`。fit：`webrtc/turn/turn.go`（`turnserver.Config.PortMin`、`PortMax`、`NonceSecret`、`MaxStreamMessage`），fib 的
A55 和 A57。

**建议的 API。** 在 `TurnConfig` 上：`relay_ports(min: u16, max: u16)`（跳过已占用的端口，范围耗尽时回答 508）、
`nonce_secret(&[u8])`（由它派生 nonce 密钥）、`max_stream_message(usize)`（下一条消息声称更大时关闭该流）。

**akit 如何使用。** `akit_webrtc::turn` 按成员设置这三项，并去掉其拒绝和警告（I112）。

## A257 akio-turn 供嵌入它的服务器使用的钩子：按用户名的中继字节、事件、其中继地址

**完成。** 已进入 akio 的 main 并锁定（自 `d8d51f61` 起，akio 的 ADR-186 更新 1）：`TurnConfig::on_relay`、`on_event`、`TurnServer::holds_relay`、`TurnStats` 的新计数。

**状态。** 由 I111 提出（2026-11-27）。`user_bandwidth` 不强制执行（服务器启动时给出警告）；服务器自身的地址
（`relay_ip`、`public_ip`）只能在 `allowed_peers` 随之列出的端口上访问，因此同一服务器的两个客户端不会经由对方的中继
地址互相中继；`/metrics` 计数数据报而非字节，也不计数事件（决定 039）。

**问题。** fit 的 TURN 角色经由 fib 的 `OnRelay(user, toPeer, n) bool` 限制每个用户名每个方向每秒中继的字节数
（`user_bandwidth`，每个用户名和方向一个令牌桶，超出的数据报被丢弃）；对 fib 的 `OnEvent`（分配、刷新、带原因的释放、带
错误码的拒绝、凭据失败）计数并记录日志；并经由 fib 的 `HoldsRelay` 让位于自身地址的 peer 只能在其中继端口上访问，
使两个客户端能互相中继，而没有人能经由中继到达 fit 的其他监听器。其 gauge 计数 permission、channel 和待定的 allocation。
akio-turn 的 `PeerFilter` 只看到 peer；其 `TurnStats` 计数 allocation 和数据报。

**证据。** 在 akio `8a9601b9` 中：`akio-turn/src/core.rs` 的 `TurnConfig::peer_allowed` 为 `Fn(SocketAddr) -> bool`；
`TurnStats` 包含 `allocations`、`to_peer`、`to_client`、`auth_failures`、`tcp_connections`、`icmp`、`ttl_expired`；没有按
中继数据报或按事件运行的回调。fit：`webrtc/turn/turn.go` 的 `onRelay`、`onEvent`、`peerAllowed`、`WriteMetrics`；`limiter.go`。

**建议的 API。** 在 `TurnConfig` 上：`on_relay(Arc<dyn Fn(&str, bool, usize) -> bool + Send + Sync>)`（用户名、是否朝向
peer、字节数；返回 false 则丢弃）、`on_event(Arc<dyn Fn(&TurnEvent) + Send + Sync>)`（`Allocated`、`Refreshed`、
`Freed { reason }`、`Refused { method, code }`、`AuthFailed`，带用户名、客户端和中继地址），在应答发出之后调用，且从不
持有 I/O 路径需要的锁；在 `TurnServer` 上：`holds_relay(SocketAddr) -> bool`；`TurnStats` 增加 `permissions`、
`channels`、`pending` 和 `dropped`。

**akit 如何使用。** `akit_webrtc::turn` 保留 fit 的限速器（每个用户名和方向一个桶，至多 65,536 个），把事件计入
`akit_turn_*` 并在 debug 级别写入 `webrtc` 日志器，并在其中继端口上访问自身地址（I112）。

## A258 在运行中的 akio-turn 服务器上修改设置，以及排空

**完成。** 已进入 akio 的 main 并锁定（自 `d8d51f61` 起，akio 的 ADR-186 更新 2）：`TurnServer::set_limits`、`set_auth`、`drain`。

**状态。** 由 I111 提出（2026-11-27）。用户、secret 和 peer 规则已经就地修改（akit 的 `AuthFn` 和 peer 过滤器读取
它们）；配额、上限或生存期的变化启动新服务器，两者共享地址时结束旧服务器的 allocation；被重新加载替换的服务器在
`-shutdown-timeout` 内继续服务（包括新客户端），然后关闭（决定 039）。

**问题。** fit 的重新加载就地修改运行中服务器的配额（`max_allocations`、`max_allocations_per_user`）、上限
（`max_permissions`、`max_channels`）和生存期（fib 的 `SetLimits`、`SetAuth`），保留 allocation；地址变化时启动新服务器并
排空旧服务器（fib 的 `Shutdown(ctx)`：新 allocation 以 508 拒绝，已有的继续刷新，直到它们结束或排空时间用完）。akio-turn
的 `TurnConfig` 在创建服务器时固定，`close_all` 立即结束所有 allocation。

**证据。** 在 akio `8a9601b9` 中：`TurnServer::new(cfg)` 把 `cfg` 保存在 `Shared` 中，无锁读取；没有再设置它的途径；
`close_all` 是唯一的关闭方式。fit：`webrtc/turn/turn.go` 的 `Apply`（`SetLimits`、`SetAuth`、`drainRunning`），fib 的 A58。

**建议的 API。** 在 `TurnServer` 上：`set_limits(TurnLimits)`（配额、上限和生存期，作用于下一个请求）、
`set_auth(AuthFn)`，以及 `drain()`（新 allocation 以 508 拒绝，已有 allocation 的刷新、permission 和 channel 照常服务），
并以 `allocations()` 观察它们结束。

**akit 如何使用。** `akit_webrtc::turn` 把配额、上限和生存期移出其静态键并就地设置；被重新加载替换的服务器进入排空，
拒绝新 allocation（I112）。

## A259 `RtcServer` 上每个 peer 自己的配置

**完成。** 已进入 akio 的 main 并锁定（自 `d8d51f61` 起，akio 的 ADR-187）：`RtcServer::accept_offer_with`。

**状态。** 由 I111 提出（2026-11-27），供 I113 使用。尚无代码依赖它；I113 计划的临时方案：服务器的配置闭包读取正在
应答的会话的编解码器，该值在 `accept_offer` 之前于调用线程上设置（`accept_offer` 同步构建 peer 的配置）。

**问题。** fit 的媒体服务器（`webrtc.media`）以每类媒体一个编解码器应答发布者，即其 offer 中第一个列于 `codecs` 的
编解码器，并以同样的编解码器应答该流的观看者，使发布者发送的正是每个观看者解码的。所有 PeerConnection 共享一个 UDP
端口（fib 的 `webrtc.Mux`），各有自己的 `Configuration`。akio-webrtc 的 `RtcServer` 用一个在克隆服务器之前设置、不带
参数调用的闭包构建每个 peer 的 `RtcConfig`。

**证据。** 在 akio `8a9601b9` 中：`akio-webrtc/src/lib.rs` 的 `RtcServer::config(self, f: impl Fn() -> RtcConfig)` 和
`Hub::accept_offer(&self, offer, handler)`，后者调用 `new_rtc()`。fit：`webrtc/media/session.go` 的 `pickCodecs` 和
`peerConfig`。

**建议的 API。** `RtcServer::accept_offer_with<H: PeerHandler>(&self, config: RtcConfig, offer: &str, handler: H) ->
Result<(Peer, String), Error>`，像闭包的配置一样在 `config` 之上设置加密提供者和 ICE 模式。

**akit 如何使用。** `akit_webrtc::media` 以其选定编解码器的配置应答发布者，并以同样的配置应答其观看者，不再借助闭包
的线程局部变量。

## A260 akio-webrtc 中供 SFU 使用的 RTP 转发

**完成。** 已进入 akio 的 main 并锁定（自 `d8d51f61` 起，akio 的 ADR-187）：`Peer::write_rtp`。

**状态。** 由 I111 提出（2026-11-27），供 I113 使用。I113 计划的临时方案：把每个发布者的帧（`on_media_data`）用
`write_media` 写给每个观看者，解包一次，为每个观看者重新打包。

**问题。** fit 的媒体服务器把发布者的 RTP 包在到达时转发给每个观看者（fib 的 `TrackLocal.WriteRTP`：使用观看者发送轨道
的 SSRC、负载类型和序号，保留头部扩展），在接收它的 I/O 线程上进行，因此观看者在一跳之后就收到每个包，无需等待整帧，
服务器对每个观看者的工作是改写包头和一次 SRTP 加密。akio-webrtc 能交付收到的 RTP（`set_rtp_mode`、`on_rtp`），但只以
样本形式发送媒体（`write_media`、`write_simulcast`），由 peer 打包。

**证据。** 在 akio `8a9601b9` 中：`akio-webrtc/src/lib.rs` 的 `Peer` 有 `write_media`、`write_simulcast`、
`request_keyframe`、`payload_type`；没有接受 RTP 包的方法。fit：`webrtc/media/session.go` 的 `forward` 和 `onTrack`。

**建议的 API。** `Peer::write_rtp(&self, mid: Mid, packet: &RtpPacket) -> Result<(), Error>`：在 `mid` 上以该 peer 的 SSRC
和为该包编解码器协商的负载类型发送，写给它的各个来源之间序号和时间戳连续（发布者被替换时），头部扩展按 URI 映射；
根据它发送过的内容应答 NACK 和 RTX。

**akit 如何使用。** `akit_webrtc::media` 以 RTP 模式运行发布者，把每个包写给其流的观看者，取代帧。

## A261 接收方的码率上限以 REMB 告知，以及按 peer 设置的 ICE consent 超时

**完成。** 已进入 akio 的 main 并锁定（自 `d8d51f61` 起，akio 的 ADR-187）：`Peer::set_receive_bitrate_cap`、`RtcConfig::set_ice_timeouts`。

**状态。** 由 I111 提出（2026-11-27），供 I113 使用。I113 计划的临时方案：`max_bitrate` 以丢弃发布者超出两秒突发量
的媒体来强制执行，但不告知发布者；无论 `ice_timeout` 如何，peer 都使用 akio 的 consent 超时。

**问题。** fit 每秒以 REMB（draft-alvestrand-rmcat-remb）告知每个发布者 `max_bitrate`，浏览器会保持在其之下，并以两秒
突发量丢弃超出的部分；并经由 fib 的 `ICEDisconnectedTimeout` 和 `ICEFailedTimeout`，结束 peer 静默 `ice_timeout`（默认
30 秒）的会话。akio-webrtc 读取远端接收方的 REMB，但不发送；其 consent freshness 超时是固定的。

**证据。** 在 akio `8a9601b9` 中：`akio-webrtc/src/rtc.rs` 解析 `Rtcp::Remb`（第 3667 行）并通告 `goog-remb`；
`Peer::request_max_bitrate` 发送 TMMBR，浏览器不予理会；`RtcConfig` 没有设置 consent 或 disconnected 超时的项。fit：
`webrtc/media/session.go` 的 `sendREMB` 和 `peerConfig`。

**建议的 API。** `Peer::set_receive_bitrate_cap(&self, bps: Option<u64>)`（以上限或更低的估计值，每秒为每个远端 SSRC
发送 REMB），以及 `RtcConfig::set_ice_timeouts(disconnected: Duration, failed: Duration)`。

**akit 如何使用。** `akit_webrtc::media` 把每个发布者限制在 `max_bitrate`，并在每个会话的配置上设置 `ice_timeout`
（借助 A259）。

## A263 akio-media 的 RTMP 服务器：消息上限、fit 的拒绝方式、推流或播放的期限

**完成。** 已进入 akio 的 main 并锁定（akit 自 `575ab8fe` 起；自 `dfea5468` 起，akio 的 ADR-197）：`RtmpConfig::max_message_bytes`、`start_timeout`；钩子的拒绝以 `NetStream.Publish.Unauthorized` / `NetStream.Play.Failed` 应答并带原因；播放的状态在订阅之后发出。

**使用。** 流媒体角色的 RTMP 监听器（akit-config、akit-media）使用它：读取 `max_message_bytes`（未给时为 8 MiB，与 fit 相同）并约束客户端的消息，`handshake_timeout` 也约束到第一次推流或播放的时间（`start_timeout`），拒绝带有 fit 的状态；作为尚不支持而拒绝的做法已移除。

**状态。** 由 I120 提出（2026-11-27）。没有工作等它：`streaming.rtmp.max_message_bytes` 作为“尚不支持”拒绝，RTMP 的拒绝方式
是 akio-media 的（临时做法记录在[进度](progress.zh-CN.md)中）。

**问题。** fit 的 RTMP 监听器限制客户端可发送的最大消息（`max_message_bytes`，8 MiB），对策略拒绝的推流答复
`NetStream.Publish.Unauthorized`、对播放答复 `NetStream.Play.Failed`，拒绝原因是密码仍在检查时会说明（客户端下次尝试即可
通过），并给客户端从连接到推流或播放的 `handshake_timeout`。akio-media 的服务器读取至多固定 16 MiB 的消息，对 hub 钩子拒绝的
推流答复 `NetStream.Publish.Denied`，在订阅之前就发送播放的 `NetStream.Play.Reset` 和 `NetStream.Play.Start`、hub 拒绝时发送
`NetStream.Play.StreamNotFound`，其 `handshake_timeout` 在握手（C2）结束时结束，之后只有 `idle_timeout` 约束一个始终不推流
也不播放的客户端。

**证据。** 在 akio `8a9601b9` 的 `akio-media/src/rtmp/mod.rs` 中：`RtmpConfig` 没有消息上限；`RtmpServer::on_open` 创建的
`ChunkReader::new()`（16 MiB 消息，32 MiB 未完成部分）；`publish` 把除 `StreamBusy` 外的每个 `HubError` 映射为
`NetStream.Publish.Denied`；`on_play` 在 `hub.subscribe` 之前发送 `Play.Reset` 和 `Play.Start`，出错时发送
`Play.StreamNotFound`；`crate::watch::Deadlines` 的 `handshake` 在 C2 之后由 `Watch::ready` 清除。

**建议的 API。** `RtmpConfig::max_message_bytes: usize`（分块读取器的消息上限，未完成部分的上限为其两倍）；hub 钩子的拒绝答复
`NetStream.Publish.Unauthorized` 或 `NetStream.Play.Failed`，以钩子的原因作为描述（或由钩子在 `HubError::Denied` 中给出状态）；
订阅成功之后再发送播放的状态；以及从接受连接到首次推流或播放的期限（`RtmpConfig::start_timeout`，或如此延长的
`handshake_timeout`）。

**akit 如何使用。** `akit_media::streaming` 的 RTMP 监听器根据 `streaming.rtmp` 设置 `max_message_bytes` 和该期限，届时读取
`max_message_bytes`；其钩子的拒绝以 fit 的方式到达客户端。

## A264 akio-media 的 RTSP 服务器：每个请求上的钩子、DESCRIBE 经过检查、无会话连接的空闲上限

**完成。** 已进入 akio 的 main 并锁定（akit 自 `575ab8fe` 起；自 `d92490d8` 起，akio 的 ADR-197）：`RtspConfig::on_request`（`RequestInfo`，在 `credentials` 之后）、DESCRIBE 询问 `on_subscribe`、`Content-Base` 保留查询参数、查询参数之后的轨道 control、`RtspConfig::idle_timeout`。

**使用。** 流媒体角色的 RTSP 监听器（akit-config、akit-media）使用它：fit 的 `rtspauth.go` 移植到 `on_request` 上（Digest、Basic 或 URL 查询；检查 DESCRIBE、ANNOUNCE、SETUP、PLAY 和 RECORD，PLAY 和 RECORD 按会话的流检查）；读取 `auth_methods`、`realm` 和 `idle_timeout`；不带质询的 403 和作为尚不支持的拒绝已移除。

**状态。** 由 I120 提出（2026-11-27）。没有工作等它：RTSP 的 `auth` 从 URL 的查询参数中取凭据、在 hub 的钩子中检查，
`auth_methods`、`realm` 和 `idle_timeout` 作为“尚不支持”拒绝（临时做法记录在[进度](progress.zh-CN.md)中）。

**问题。** fit 用监听器的策略检查每个推流或播放的 RTSP 请求（fib 的 `OnRequest`）：DESCRIBE 和播放用的 SETUP 按其 URL 指名的
流检查播放，ANNOUNCE 检查推流，PLAY 和 RECORD 按连接会话的流检查播放和推流，凭据取自 `Authorization` 字段（Digest，带它自己的
无状态 nonce 和 realm，或在提供时用 Basic）或 URL 的查询参数；拒绝时答复带质询的 401、403，或在密码检查中时答复带 `Retry-After`
的 503。akio-media 的服务器有 `RtspConfig::credentials`，它要求每个请求都认证，且不告诉钩子用户是谁；以及 hub 的钩子，只在
ANNOUNCE、SETUP 和 PLAY 的订阅时被询问，且只带 URL 的查询参数；DESCRIBE 不经询问就答复流的 SDP，其 `Content-Base` 省去了
URL 的查询参数，因此客户端随后发送的 SETUP 和 PLAY 不带凭据。录制的 SETUP 若其 URL 把查询参数写在轨道控制之前（ffmpeg 在带
查询参数的 ANNOUNCE 之后就这样写，`rtsp://h/live/cam?token=T/streamid=0`），会得到 404：控制是在路径中查找的。无会话的连接受
`session_timeout` 约束，而 fit 为它单设 `idle_timeout`。

**证据。** 在 akio `8a9601b9` 的 `akio-media/src/rtsp/mod.rs` 中：`RtspSession::handle` 对除 OPTIONS 外的每个请求检查
`cfg.credentials`，答复带两种质询的 401；`describe` 直接读取 `hub.stream_info`，写出的 `Content-Base` 不带查询参数；`setup`
以 `?` 之前的 URL 按控制匹配录制的媒体；`PeerInfo` 带有协议、对端和查询参数；`on_open` 的期限为 `request_timeout` 和
`session_timeout`。akit 的 `crates/akit/tests/media.rs` 显示 ffmpeg 带 `?token=` 的 RTSP 推流在 akit 得到 404，在 fit 被接受。

**建议的 API。** `RtspConfig::on_request: Option<Arc<dyn Fn(&RequestInfo<'_>) -> Option<Response> + Send + Sync>>`，在处理
请求之前、在其连接的线程上调用，带方法、URL、头字段、连接的会话路径（如有）以及是否在录制；返回的 `Response` 代替原处理答复
该请求。DESCRIBE 经过 hub 的 `on_subscribe`，其 `Content-Base` 保留查询参数；轨道的控制写在查询参数之后也接受（fit 的
`rtspPath`）。以及用于无会话连接的 `RtspConfig::idle_timeout`。

**akit 如何使用。** 把 fit 的 `streaming/rtspauth.go` 移植到该钩子上（带 fit 的 nonce 的 Digest、Basic、查询参数；401、403、
503）；读取 `streaming.rtsp` 的 `auth_methods`、`realm`（akit 的默认值为 `akit`，决定 037）和 `idle_timeout`。

## A265 akio-media 的 SRT 服务器：访问控制语法中资源的查询参数

**完成。** 已进入 akio 的 main 并已锁定（自 `575ab8fe` 起；akio `f363d3c4`，akio 的 ADR-197）：`StreamId::parse` 把 `r=` 的查询参数拆入 `query`；akit 以 `BAD_REQUEST` 拒绝这样的 stream ID 的临时方案已移除，改为读取查询参数中的凭据（`streaming.rs` 的 `srt_with_stream_ids`）。

**状态。** 由 I122 提出（2026-11-27）。没有工作等它：akit 以 1400（错误请求）拒绝这样的 stream ID，而不是在带查询参数的路径下
推流或播放（临时做法记录在[进度](progress.zh-CN.md)中）；token 放在 `s=` 中，或放在普通 stream ID 的查询参数中。

**问题。** fit 从访问控制语法的资源的查询参数中取凭据，`#!::r=live/cam?token=T,m=publish`，与普通 stream ID `live/cam?token=T`
相同（fit 的 `parseStreamID`）。akio-media 的 `StreamId::parse` 只拆分普通 stream ID 的查询参数：访问控制语法的 `r=` 整个作为
资源，于是 hub 路径会是 `live/cam?token=T`。

**证据。** 在 akio `8a9601b9` 的 `akio-media/src/srt/listener.rs` 中：`StreamId::parse` 对不带 `#!::` 的 stream ID 设置
`query`，否则原样取 `r=`；服务器以 `id.resource` 推流和播放。

**建议的 API。** `StreamId::parse` 把 `r=` 的查询参数拆到 `query` 中（只有查询参数的 `r=` 被拒绝），与 fit 相同；或在 `SrtConfig`
中提供解析钩子。

**akit 如何使用。** `akit_media::streaming` 的 SRT 连接钩子像读取普通 stream ID 那样读取查询参数中的 token 或用户和密码，并不再
拒绝这样的 stream ID。

## A266 akio-media 的 HTTP-FLV 和 HLS 在路径前缀下工作，以及同时提供两种格式的 HLS

**完成。** 已进入 akio 的 main 并锁定（akit 自 `575ab8fe` 起；自 `f904c660` 起，akio 的 ADR-197）：`HttpFlvConfig::prefix`、`HlsConfig::prefix`、`HlsConfig::formats`。

**使用。** `httpflv` 和 `hls` 处理器（akit-media）使用它：akio-media 接收处理器的 `prefix`（`HttpFlvConfig::prefix`、`HlsConfig::prefix`），请求路径保持原样，一个 `Hls` 提供两种分段格式（`HlsConfig::formats`）；路径改写和第二个服务已移除。加密频道仍每种格式一个服务，因为密钥提供者不知道格式。

**状态。** 由 I123 提出（2026-11-27）。没有工作等它：akit 的 `httpflv` 和 `hls` 在 `prefix` 不是 `/` 时，调用 akio-media 之前把
请求路径设为去掉前缀的路径，`hls` 每种格式各用一个 `Hls`（临时做法记录在[进度](progress.zh-CN.md)中）。

**问题。** fit 的处理器在路由的前缀下提供其流（`/hls/live/cam/index.m3u8` 播放 `live/cam`），并由同一个处理器提供任一种分片
格式，另一种用 `?format=`。akio-media 的 `HttpFlv` 和 `Hls` 从整个路径取流，且一个 `Hls` 只有一种格式。为适配它们而修改路径会
改变访问日志写的内容，两个 `Hls` 则在两个 `max_bytes` 下保存两套分片。

**证据。** 在 akio `8a9601b9` 中，`akio-media/src/httpflv.rs`：`path_of(ctx.path(), ".flv")`；`hls.rs`：`HlsConfig::format`，
一个 `SegmentFormat`，播放列表的路径从 `ctx.path()` 解析。

**建议的 API。** `HttpFlvConfig::prefix` 和 `HlsConfig::prefix`（路径中流之前的部分），以及 `HlsConfig::formats`（同一个 `Hls`
提供的更多格式，播放列表按 `?format=` 选择，分片按扩展名选择），与 fib 的 `HandlerConfig.Prefix` 和 `Formats` 相同。

**akit 如何使用。** `akit_media::handlers` 把前缀和两种格式交给各自的一个服务，不再改写请求路径。

## A267 akio-media 的 WHEP：等待推流者

**完成。** 已进入 akio 的 main 并锁定（akit 自 `575ab8fe` 起；自 `a48a423f` 起，akio 的 ADR-197）：`WhipConfig::play_wait`、`max_play_waiters`；`RtcMediaConfig::republish_wait`。

**使用。** 流媒体角色的 WebRTC 端口（akit-media）使用它：WHEP 请求等待发布者 `streaming.webrtc.play_wait`（同时最多 1024 个），观众等待重新发布 10 秒，与 fib 相同；play_wait 不生效的警告已移除。

**状态。** 由 I124 提出（2026-11-27）。没有工作等它：akit 的 `stream_whep` 对没有推流者的流的 offer 立即答复 404，不管
`streaming.webrtc.play_wait` 怎么设（设置它时 `akit run` 记录一条警告），推流者离开时观众立即结束（临时做法记录在
[进度](progress.zh-CN.md)中）。

**问题。** fit 的 `streaming.webrtc.play_wait` 让 WHEP offer 等待一个还没有推流者的流，请求保持住，推流者到来时答复，超时未到
则答复 404，最多 1024 个 offer 同时等待；fit 的观众在推流者离开时会等下一个推流者 10 秒（重新推流、编码器重连）。akio-media
的 `WhipServer` 对这样的 offer 立即答复 404，`RtcMedia` 的观众在流结束时被关闭。akit 自己无法保持请求，除非自己订阅，而订阅的
sink 在流的互斥锁下运行，必须在另一个线程上把请求交回服务器。

**证据。** 在 akio `d8d51f61` 中，`akio-media/src/whip.rs`：`stream_info(&path)` 不在推流时 `offer` 答复
`HubError::NotFound`；`webrtc.rs`：`Player` 订阅时 `SubscribeOptions` 不带 `wait` 或 `start_wait`。fib 的 `media/rtc`：
`Config.PlayWait`、`MaxPlayWaiters`（1024）和 `RepublishWait`（10 秒）。

**建议的 API。** `WhipConfig::play_wait` 和 `max_play_waiters`（保持 offer，流有轨道后发出答复，超过等待期限答复 404，超过上限
答复 503），以及 `RtcMediaConfig::republish_wait`（观众的订阅等待下一个推流者）。

**akit 如何使用。** 把 `streaming.webrtc.play_wait` 设到角色的 `WhipServer` 上，去掉警告，重新推流的等待与 fit 一样为 10 秒。

## A268 绑定在端口 0 的监听器上的 `RtcServer`

**状态。** 已在 akio 的 main（`932474df`，akio 的
ADR-192），尚未固定，按建议实现：`RtcServer::set_host_candidates(&self, addrs)`
为此后创建的 peer 替换服务器的 UDP host 候选（component
1），任何克隆上都能调用。创建服务器时不给地址（端口 0 的地址被略过），绑定监听器，从 `Engine::local_addrs`
/ `Engine::listeners` 读出端口再交给它；TCP、RTCP、server-reflexive 与 relayed
候选保留。自 `14866da8` 起已固定并使用：探测套接字已去掉（由 I124 提出，2026-11-27）。

**问题。** 答复的 host 候选要写明对端到达服务器的端口，所以 `RtcServer::new` 在它所服务的监听器绑定之前就要拿到候选；端口为 0
的监听器（fit 的测试和 `"listen": "127.0.0.1:0"` 的配置都这样用）绑定到哪个端口只有 `Engine::add_listener` 才知道。fib 的
`Mux` 在绑定之后读取绑定的地址。

**证据。** 在 akio `d8d51f61` 中，`akio-webrtc/src/lib.rs`：`RtcServer::new(addrs)`，候选在构造时固定
（`host_candidates(&addrs)`）；`akio-media/tests/webrtc_media.rs`：`setup` 绑定一个探测套接字来找端口。

**建议的 API。** `RtcServer::set_host_candidates`（或端口为 0 的候选在服务器所服务的监听器绑定后取其端口），或由调用方绑定套接字的
`Listener::udp_from_std`。

**akit 如何使用。** 按配置绑定角色的 WebRTC 监听器，从它得到的端口取候选，不再探测；以同样方式找端口的 `webrtc.media`（I113）也一样。
## A283 运行在调用者引擎上的 BitTorrent 客户端

**完成。** 已进入 akio 的 main（akio `55a687f1`，ADR-196），自 `575ab8fe` 起已固定。`ClientConfig::engine: Option<Arc<Engine>>`，一个已启动的引擎：客户端在同一端口号上添加 TCP 监听器（`Engine::add_listener`）并绑定 UDP socket（`Engine::bind_udp`，需要引擎有 `udp_client_threads` 或 UDP 监听器，否则 `InvalidInput`），在其上拨号并运行 tracker 和 web seed 客户端；`Client::close` 移除其监听器和 socket，引擎和其他客户端继续运行。akit 锁定该版本的 akio 后，角色即可传入 `Host::engine`。

**状态。** 由 I150 为 I152 提出（2026-11-27）。已在 akio 的 main 并已固定（自 `575ab8fe` 起），akio 的 ADR-196；客户端角色使用它，其客户端运行在监听器的引擎上，端口加入该引擎、客户端关闭时移除：它自己的引擎已移除（2026-11-29）。

**问题。** fit 的客户端角色在监听器的引擎上运行 fib 的客户端（fib 的 A79，`Config.SharedEngine`）：网关与其角色共用一个引擎、一组 I/O
线程和限制，akit 的其他角色也是如此（`akit_roles::host::Host::engine`）。akio-bittorrent 的 `Client::new` 总是建立并启动它自己的
`Engine`（每个监听器 `ClientConfig::threads` 个 I/O 线程，另有供 tracker 和 web seed 使用的客户端线程）。

**证据。** 在 akio `a8171fda` 上，`crates/akio-bittorrent/src/client/mod.rs`：`Client::new` 调用
`Engine::builder().listen(Listener::tcp(listen)...).listen(Listener::udp(listen)...).build()` 和 `engine.start()`；
`ClientConfig` 没有引擎字段。

**建议的 API。** `ClientConfig::engine: Option<Arc<Engine>>`：设置时，客户端把它的 TCP 监听器（`Engine::add_listener`）和 UDP 绑定
（`bind_udp`）加入这个运行中的引擎，在其上拨号并运行 tracker 和 HTTP 客户端，`Client::close` 移除它们，引擎及其上的其他客户端继续运行。

**akit 的用法。** 客户端角色像隧道和 LLM 角色一样传入 `Host::engine`，其端口加入监听器的引擎。

## A284 BitTorrent 客户端按地址拒绝 peer、限制其连接、在运行时修改其限制

**完成。** 已进入 akio 的 main，尚未锁定（akio `9772e107` 和 `0c0f3409`，ADR-196），按建议实现。`ClientConfig::filter: Option<PeerFilter>`（`true` 为允许；被拒绝的 peer 在 TCP 连接打开时即关闭，其 uTP 连接被忽略，从不拨号也不记下，其 DHT 查询不应答），`Client::set_filter` 和 `refilter`；`ClientConfig::max_conns`（200）、`max_half_open`（32）、`disk_queue_bytes`（64 MiB）；`Client::limits`/`set_limits(Limits)` 和 `Torrent::limits`/`set_limits(TorrentLimits)` 原地修改上限、上传名额和速率并保留 peer（调低后断开传输字节最少的 peer）；`Client::connections`、`half_open`、`disk_queued`。与 fib 的一处不同：超过 `disk_queue_bytes` 时 akio 停止请求块，而不是暂停读 peer（uTP 没有暂停读）；字节数仍以上限加已请求的块为界。

**状态。** 由 I150 为 I152 和 I154 提出（2026-11-27）。已在 akio 的 main 并已固定（自 `575ab8fe` 起），akio 的 ADR-196；客户端角色使用它（2026-11-29）：重载原地设置 `max_conns_per_torrent` 和 `upload_slots`，不再建立新客户端；随 I154b，客户端的 `access`（角色自己的，然后是全局的）成为其过滤器，重载拒绝的 peer 被关闭（`refilter`），读取其 `max_conns`、`max_half_open` 和 `disk_queue_bytes` 并原地设置，种子或分类的 `max_conns` 和 `upload_slots` 成为其 `TorrentLimits`：对它们的"尚不支持"拒绝已移除。

**问题。** fit 的客户端（fib 的 A77 和 A78）按地址拒绝 peer（角色的 `access`：被拒绝的 peer 一经 TCP 连接即被关闭，其 uTP 连接被忽略，
从不被拨号，作为 DHT 节点得不到应答），限制客户端的总连接数（`max_conns`，200）和同时进行的拨号数（`max_half_open`，32），限制等待写盘的
已接收块（`disk_queue_bytes`，64 MiB，超过时暂停读取 peer），并原地修改其限制（`Client.SetLimits`、`Torrent.SetLimits`），保留 peer。

**证据。** 在 akio `a8171fda` 上，`ClientConfig` 有 `max_peers_per_torrent` 和 `upload_slots`，只由 `Client::new` 读取一次，没有过滤器、
没有客户端范围的连接或拨号上限，也没有等待池的分片上限；`Client::set_rate_limits` 和 `Torrent::set_rate_limits` 只修改速率。

**建议的 API。** `ClientConfig::filter: Option<Arc<dyn Fn(&SocketAddr) -> bool + Send + Sync>>` 和 `Client::refilter()`（关闭现在被拒绝的
已连接 peer）；`ClientConfig::max_conns`、`max_half_open`、`disk_queue_bytes`；`Client::set_limits(Limits)` 和 `Torrent::set_limits`，
用于连接数、上传槽和速率。

**akit 的用法。** 角色在每次应用配置时根据其 `access` 和全局访问控制设置过滤器并重新过滤，原地修改其限制。

## A285 tracker 服务器的存储：所有 peer 的上限、原地修改上限、列出种子

**完成。** 已进入 akio 的 main（akio `d6240cd6`，ADR-196），自 `575ab8fe` 起已固定。所有 peer 的上限是 `TrackerConfig::max_total_peers`（500,000）：akio 的 `max_peers` 已表示一次应答给出的最多 peer 数（fib 的 `MaxNumWant`），所以 akit 的 `max_peers` 对应 `max_total_peers`。`TrackerServer::set_config`/`config` 保留 swarm，`peers()` 统计 peer 数，`range(|InfoHash, ScrapeStats| -> bool)` 遍历 swarm。`http()` 和 `udp()` 按 fib 的方式应答（除非 `0` 否则紧凑、缺少 `left` 视为下载者、`default_num_want` 50、`min_interval`、`external ip`、`peers6`、`tracker is full`、`unregistered torrent`、错误查询用 fib 的原因、UDP 应答不超过 1,400 字节、过期的连接 ID 被丢弃），`TrackerConfig::allow_fn` 和 `authorize`（`TrackerAuth`，含请求的 passkey）以各自的原因拒绝。UDP 请求不带 URL（不读取 BEP 41 的 URL 数据），因此 `authorize` 对它们看到空 URL。

**状态。** 由 I150 为 I151 提出（2026-11-27）。已在 akio 的 main 并已固定（自 `575ab8fe` 起），akio 的 ADR-196；tracker 角色使用它（2026-11-29）：读取 `max_peers` 并设为 `max_total_peers`，重载以 `set_config` 原地设置存储的上限并保留 swarm，`/api/stats` 和指标统计其 `peers`，公开 tracker 的 `/api/torrents` 以 `range` 遍历存储：上限变化时新建存储和对 `max_peers` 的拒绝已移除。角色在存储之上继续使用自己的 HTTP 和 UDP 应答（决定第 110 行）。

**问题。** fit 的 tracker 存储（fib 的 `MemoryStore`，A85）限制所有种子的 peer 总数（`max_peers`，默认 500,000，约 80 MiB），原地修改其上限
和 TTL（`SetConfig`），列出其种子（`Range`，用于在页面上显示公开 tracker 的种子），并计数其 peer（`Peers`，用于统计）。

**证据。** 在 akio `a8171fda` 上，`TrackerConfig` 只有 `max_swarms` 和 `max_peers_per_swarm`，由 `TrackerServer::new` 读取；
`TrackerServer` 有 `swarms()` 和 `stats(&InfoHash)`，没有 peer 计数，没有修改配置的方法，也无法遍历其 swarm。

**建议的 API。** `TrackerConfig::max_peers`（所有 swarm 合计；超出的 peer 仍得到 peer 列表，与超出 `max_peers_per_swarm` 时一样）；
保留 swarm 的 `TrackerServer::set_config(TrackerConfig)`；`TrackerServer::peers() -> usize`；
`TrackerServer::range(|InfoHash, ScrapeStats| -> bool)`。

**akit 的用法。** 角色读取 `max_peers`，重载时原地设置上限，并在其控制台上列出公开 tracker 的种子和 peer 数。

另外，为了让角色能直接使用 `TrackerServer::http()` 和 `udp()`（I151 在 `TrackerServer::announce` 和 `stats` 之上用自己的
代码应答两者，这一临时做法记录在[进度](progress.zh-CN.md)中）：应答与 fib 一致（请求的 `compact` 除非为 `0` 都视为开启、缺少
`left` 视为 leecher、缺少 `numwant` 或为 -1 时给 50 个 peer、`min interval`、`external ip`、`peers6`、`tracker is full`、UDP
应答不超过 1,400 字节、连接 ID 不属于该客户端的 UDP 请求被丢弃而非应答、错误查询使用 fib 的 failure reason），以及允许 info
hash 和授权请求的钩子（`TrackerConfig::allow_fn`、`authorize`），其拒绝即 failure reason。

## A286 磁力链接的种子使用自己的存储目录

**完成。** 已进入 akio 的 main，尚未锁定（akio `7c3e8c43`，ADR-196），两种建议都实现了：`AddOptions::dir`（info 确定后在该目录下创建种子的 `FileStorage`，磁力链接同样适用）和 `AddOptions::storage_opener`（`StorageOpener`，以 `Info` 调用一次）。

**状态。** 由 I150 为 I153 提出（2026-11-27）。已在 akio 的 main 并已固定（自 `575ab8fe` 起），akio 的 ADR-196；客户端角色使用它（2026-11-29）：种子以 `AddOptions::dir` 添加，分类中的磁力链接从第一个分片起就下载到其目录：元数据到达后将其移除、删除其写在 `download_dir` 下的内容并以其 .torrent 重新添加的临时做法已移除。

**问题。** fit 把种子下载到其分类的目录中，磁力链接的种子也一样（fib 的 `StorageOpener`，在 info 到达时调用）。akio-bittorrent 的
`AddOptions::storage` 接受由种子的 `Info` 建立的存储（`FileStorage::new(dir, &info)`），而磁力链接此时还没有 info；不设置时文件放在
`ClientConfig::data_dir` 之下。

**证据。** 在 akio `a8171fda` 上，`AddOptions::storage: Option<Arc<dyn Storage>>`；`FileStorage::new(impl AsRef<Path>, &Info)`。

**建议的 API。** `AddOptions::dir: Option<PathBuf>`（种子的 info 已知时在其下建立 `FileStorage` 的目录），或以 `Info` 调用的存储打开函数。

**akit 的用法。** 分类和 `download_dir` 的变化，用于以磁力链接添加的种子。

## A287 等待分片的种子字节读取器，以及文件优先级

**完成。** 已进入 akio 的 main（akio `906253d3`，ADR-196），自 `575ab8fe` 起已固定。`Torrent::reader(file) -> Option<Reader>`；`Reader::read_at(offset, len, done)` 先于其他分片请求所需分片，在分片拥有并校验后于客户端的磁盘池上调用 `done`；`set_readahead`（默认 4 MiB）接着按顺序请求其后的分片；等待中的读有上限（每个种子 1,024 个，之后 `WouldBlock`），种子被移除或客户端关闭时以 `Interrupted` 失败。`Torrent::set_file_priorities(&[FilePriority::{Skip, Normal, High}])`（可在磁力链接的 info 到达前设置，到达后生效）、`file_priorities`、`is_wanted_complete`。

**状态。** 由 I150 为 I155 提出（2026-11-27）。已在 akio 的 main 并已固定（自 `575ab8fe` 起），akio 的 ADR-196；客户端角色使用它（2026-11-29）：添加时和 PATCH 中 fit 的文件优先级（fib 的 0 到 7：0 跳过文件，5 到 7 优先），保存在 `torrents.json` 中并映射到 akio 的三级，不再以 501 拒绝；跳过了文件的种子在有了想要的分片后即完成。`bt_stream`（I155）基于 `Torrent::reader` 读取。A287 未提供的顺序下载和文件已有的字节数另以 A320 提出。

**问题。** fit 的 `bt_stream` 在种子下载期间播放其文件：一个读取器（fib 的 `Reader`），其读取先请求所需的分片并等待它们，预读有上限；
临时种子只下载被播放的文件（文件优先级）。

**证据。** 在 akio `a8171fda` 上，`Torrent` 没有读取其字节的方法，也没有文件或分片优先级。

**建议的 API。** `Torrent::reader(file) -> Reader`，其 `read_at(offset, len, done)` 在分片校验后于池上完成，带预读上限；以及
`Torrent::set_file_priorities`。

**akit 的用法。** `bt_stream` 由它应答范围请求，从不在 I/O 线程上等待。

## A288 种子的 tracker 和 web seed 的状态，以及原地重新校验

**完成。** 已进入 akio 的 main（akio `8f165a95`，ADR-196），自 `575ab8fe` 起已固定。`Torrent::trackers() -> Vec<TrackerState>`（上一次和下一次 announce、间隔、是否进行中、成功次数、失败次数和最后的错误、peer、做种者、下载者），`Torrent::web_seeds() -> Vec<WebSeedState>`，`PeerInfo::source: PeerSource`（`Tracker`、`Dht`、`Pex`、`Lsd`、`Incoming`、`Manual`），`Torrent::reannounce`，以及在磁盘池上原地进行的 `Torrent::recheck()`（断开 peer，之后重新拨号）。为 I156：`metainfo::Builder::build_path_files(root, files)` 用根目录下列出的文件构建种子，`Builder::stop_flag(Arc<AtomicBool>)` 让构建中途以 `MetaError::Stopped` 停止。

**状态。** 由 I150 为 I157 和 I156 提出（2026-11-27）。已在 akio 的 main 并已固定（自 `575ab8fe` 起），akio 的 ADR-196；客户端角色使用它（2026-11-29）：种子的 tracker 带有其 announce 状态（上次和下次、间隔、失败次数和错误、peer 数、做种者、下载者；混合种子的 v2 哈希作为 `v2`），按来源的 peer 和 web seed 的状态，重新校验原地进行，保留种子的位置、计数和暂停状态；`whole_dir` 以 `build_path_files` 构建遍历保留的文件，停止的条目以 `stop_flag` 停止其构建。决定 042 的临时做法（未知状态、以重新添加种子做的重新校验、有排除文件时拒绝 `whole_dir`、运行到结束的构建）均已移除。akio 不保存的内容（区分出的拒绝、警告、`min interval`、scrape、按来源已知的地址）被省略或标为未知（决定第 112 行）。

**问题。** fit 的 Admin API 和页面显示每个 tracker 的 announce（上次、下次、错误、得到的 peer）、peer 来源和 web seed 的状态
（fib 的 A87），并原地重新校验种子的数据（fib 的 A88）。

**证据。** 在 akio `a8171fda` 上，`Torrent` 有 `peers()` 和 `stats()`；tracker 的失败只以 `TorrentEvent::TrackerError` 报告；没有重新校验。

**建议的 API。** `Torrent::trackers() -> Vec<TrackerState>`、`Torrent::web_seeds()`、`Torrent::recheck()`。

**akit 的用法。** `/bittorrent/torrents/<id>/trackers` 和重新校验操作。

**另外，为 I156（2026-11-28）。** 发布目录（fit 的 I202 和基于 fib A80–A86 的 I209）需要 `metainfo::Builder` 接受根目录下的
文件列表（使 `whole_dir` 能排除 `exclude`、点文件和符号链接排除的内容；目前 `build_path` 整体读取目录），以及能由标志或令牌中途
停止的构建。在此之前，akit 只在没有被排除内容时发布 `whole_dir`，并让不再需要的构建运行到结束（决策 042）。

## A277 客户端响应的对端证书链，以及为调用方保留被拒绝的证书

**状态。** 已在 akio 的 main（`d299b182`，akio 的
ADR-193），尚未固定。`ClientResponse::peer_certificates` 与
`ResponseHead::peer_certificates`（`Option<Arc<[Vec<u8>]>>`，叶证书在前）携带应答所在连接握手验证过的证书链，HTTP/1.1
与 HTTP/2 都有。客户端拒绝的证书使请求以
`ClientError::Tls(Box<RefusedCertificate>)` 失败（`chain`
为服务器发来的原样，`reason` 为 `Refusal::{PinMismatch, Untrusted,
Revocation}`，另有 alert 与说明），与 `Io`/`Closed`
区分开；`H2Client::dial`/`connect` 给出 source 为 `RefusedCertificate` 的
`io::Error`；普通 akio-tls 连接可在 `on_close` 中用
`akio_tls::refused_certificate(c.inner())`
读取。被拒的证书链未经证明（握手在服务器证明持有私钥之前就停止了）：用于展示和 pin，正如 fit 的
`tls_untrusted`/`tls_pin_mismatch`。自
`14866da8` 起已固定并使用：探测（`Transport::probe`）已去掉（由 I132 提出，2026-11-27）。

**问题。** fit 的集群管理端（`cluster/transport.go`）在每次握手都会运行的 `VerifyConnection` 中自己检查成员的证书，
对照 pin、成员的 CA 或系统的 CA，无论结果如何都保留证书：被拒绝的证书连同指纹展示给人，以便固定；概览显示每个成员的证书。
akio 的 HTTP 客户端给出的响应不带其连接握手时看到的证书链（`ClientResponse` 没有对端证书），akio-tls 的客户端在拒绝证书时
使握手失败，却不让调用方看到证书：请求以 `Io` 或 `Closed` 失败，无法区分证书被拒和连接被拒。

**证据。** 在 akio `a8171fda`，`akio-http/src/client.rs` 的 `ClientResponse` 有 `status`、`headers`、`body`、`trailers`、
`pushed`、`url`；`akio-tls/src/proto/client.rs` 的 `peer_certificate` 从 `verify_chain` 或 `pinned_leaf_key` 返回
`Fatal`，证书链被丢弃；`tls_info` 只对调用方持有的连接给出证书链。

**建议的 API。** `ClientResponse::peer_certificates: Option<Arc<[Vec<u8>]>>`（作答连接的证书链，叶证书在前，如同
`akio_tls::peer_chain` 对服务端给出的）；以及校验服务器证书失败的握手的 `ClientError::Tls { alert, chain: Vec<Vec<u8>> }`，
带上被拒绝的证书链（或回调 `ClientConfigBuilder::on_refused(Fn(&[Vec<u8>]))`）。

**akit 如何使用。** `akit_cluster::transport` 为状态的 `tls` 读取每次调用所在连接的证书，并从错误中读取被拒绝的证书，
得出 `tls_untrusted` 和 `tls_pin_mismatch`；探测（`Transport::probe`：一条不做校验的 TLS 连接，发送不带凭据的请求，读取
`tls_info` 的证书链，再用 akio-x509 的校验器或 pin 检查）随之去掉。
## A295 akio-media 的 MP4 读取器：跳过样本表的探测，以及构建之前就知道表的大小

**完成。** 已进入 akio 的 main 并锁定（akit 自 `575ab8fe` 起；自 `ea3516d1` 起，akio 的 ADR-197）：`mp4::Prober`（`ProbedMovie`、`TableCounts`）、`SampleIndex::estimate_bytes`、`index_bytes_estimate`。

**使用。** 媒体库的扫描（akit-media）使用它：用 `mp4::Prober` 探测文件，每个文件读取若干 KB，轨道的表在读取前由 `index_bytes_estimate` 估算大小，电影缓存据此接纳电影；为探测而整个读取 `moov` 的做法已移除。媒体数据被截断的文件会被列出，在提供时被拒绝，与 fit 相同。

**状态。** 由 I141 提出（2026-11-27）。没有工作等它：akit 的媒体库探测文件时整个读取其 `moov` 并用 `Movie::parse` 解析，只保留
所描述的内容，提供文件时再解析一次（临时做法记录在[进度](progress.zh-CN.md)中）。

**问题。** fit 的探测（fib 的 `mp4.Open`）读取到 `moov` 为止的盒子头部，以及除样本表之外的 `moov`，样本表只取其条目数：无论文件
多长都只读几 KB；`Track.TableBytes` 在读取之前就由这些条目数给出表的大小，使媒体库的缓存按大小接纳或淘汰它。akio-media 的
`Movie::parse` 整个接受 `moov` 并构建每条轨道的索引：探测一部两小时的影片要读取并解析约 10 MB，同时至多 `max_probes`（4）个，
受 `Limits::max_moov_bytes`（64 MiB）限制；影片的大小要构建之后才知道。

**证据。** 在 akio `d8d51f61` 中，`akio-media/src/mp4/mod.rs`：`Movie::parse(moov: &[u8], ..)` 整个接受该盒子，`Locator` 停在其
头部；`mp4/parse.rs` 为每个 `trak` 构建 `SampleIndex`。

**建议的 API。** 一个与 `Locator` 一样 sans-io 的 `Prober`，请求 `moov` 的各个盒子，但跳过 `stbl` 中各表（`stts`、`ctts`、`stss`、
`stsc`、`stsz`/`stz2`、`stco`/`co64`）的内容，保留其条目数，给出一个各轨道带有编解码器、编辑列表和时长而没有索引的 `Movie`；以及
`SampleIndex::estimate_bytes(counts)`（或 `Mp4Track::index_bytes_estimate`），由条目数给出索引将占用的字节数。

**akit 如何使用。** 媒体库的扫描用它探测，每个文件只读几 KB；影片缓存在读取之前按估计值接纳影片，与 fit 的表缓存相同。

## A296 处理器可在其引擎上设置的定时器

**状态。** 已在 akio 的 main（`8dff4488`，akio 的
ADR-195），尚未固定。`Suspended::deadline(after, on_expiry) ->
Deadline<Suspended>`（以及
`Detached::deadline`）：先到者得到请求，要么是工作一方（`Deadline::take()`，同时取消定时器；超时之后返回
`None`），要么是在 akio-http 定时器线程上运行的 `on_expiry`（`|s| s.resume(|ctx|
ctx.text(503, ..))`）。其余定时需要（频道的节奏、推送的重试）akio 早有公开的定时器：调用所在 I/O
线程上的 `akio::timer::after`，以及任意线程上可取消的
`akio::timer::after_send`（`SendTimer::cancel`）；自 `14866da8` 起已固定并使用：
akit-media 的计时线程已去掉（由 I142 提出，2026-11-28）。

**问题。** 在别处（媒体库的文件池）运行工作期间挂起请求的处理器，必须在超过其 `timeout` 时回答 503（fit 的 `vod` 用
`time.AfterFunc`）。akio-http 的定时器和 akio-media 的 `timer::after` 都是内部的；处理器没有公开的方法在其引擎上延时运行回调。

**证据。** 在 akio `d8d51f61` 中，`akio-media/src/timer.rs`：`pub(crate) fn after`；akio-http 的 `timer.rs` 和 `deadline.rs`
服务于其自身的超时；`Context`、`Suspended` 和 `Detached` 都没有定时器。

**建议的 API。** `Suspended::deadline(d, f)`（或 `Context::after(d, f) -> TimerHandle`，带 `cancel`）：除非请求先被恢复或定时器
被取消，`f` 在 `d` 之后于连接的 I/O 线程上运行。

**akit 如何使用。** `vod` 在挂起的请求上设置超时，去掉自己的计时线程。


## A297 akio-media 的基于 TLS 的 RTMP 客户端

**完成。** 已进入 akio 的 main 并锁定（akit 自 `575ab8fe` 起；自 `b49bb0da` 起，akio 的 ADR-197）：`rtmps://`（`RtmpUrl::tls`、`RtmpClientConfig::tls`）。

**使用。** 流媒体角色的推送目标（akit-config、akit-media）使用它：接受 `rtmps://` URL（未给端口时为 443），通过 TLS 推送；作为尚不支持而拒绝的做法已移除。

**状态。** 由 I146 提出（2026-11-28）。akit 把推送目标的 `rtmps://` URL 作为尚不支持而拒绝；fit 可以推送到 RTMPS 接入点（fib 的客户端
通过 TLS 拨号）。

**问题。** CDN 的接入点越来越多地接受 RTMPS（有些只接受它）。akio-media 的 `rtmp::client::RtmpUrl::parse` 拒绝 `rtmps://`，`push`
用明文 TCP 拨号。

**证据。** 在 akio `d8d51f61` 中，`akio-media/src/rtmp/client.rs`：`ClientError::BadUrl` 的文档（“`rtmps://` is not supported”），
`dial` 使用 `Engine::dial`。

**建议的 API。** `RtmpUrl::parse` 接受 `rtmps://`（默认端口 443），`push` 和 `pull` 用 akio-tls 的客户端拨号
（`RtmpClientConfig::tls: Option<ClientConfig>`，默认使用系统根证书），SNI 为 URL 的主机。

**akit 将如何使用。** 推送目标的 `rtmps://` 像 `rtmp://` 一样读取并推送。

## A298 告诉其所有者会话开始和结束的 RTMP 与 SRT 客户端

**完成。** 已进入 akio 的 main 并锁定（akit 自 `575ab8fe` 起；自 `b3cfa610` 起，akio 的 ADR-197）：`RtmpClientConfig::on_state`、`RtmpClient::stats`；`srt::push_with`（`SrtPushConfig { on_connect, on_close, source_wait }`）。

**使用。** 流媒体角色的 RTMP 推送目标（akit-media）使用它：客户端进入的每个状态（`on_state`）推动推送，结束的客户端（包括因凭据被拒）按推送自己的退避重试，并计入其字节数（`stats`）；对流的监视和客户端自带的 `Reconnect` 已移除。SRT 目标保留自己的会话处理器，它本就能得知握手和关闭。

**状态。** 由 I146 提出（2026-11-28）。akit 中的权宜做法：RTMP 推流把重试交给客户端的 `Reconnect`，并在媒体中心里监视其流（一个等待的
订阅），在发布者回来时重新启动客户端；其状态从 `RtmpClient::state` 读取，没有失败次数和字节数。SRT 推流用 `srt::dial` 和 akit 自己的
会话处理器拨号，处理器听到握手和关闭，并像 `srt::push` 那样自己把流封装成 MPEG-TS。

**问题。** 转推流的网关（fit 的推送目标）按自己的时间表重连目标，统计其连接和失败次数，并在状态变化时报告状态，而不轮询。akio-media 的
`rtmp::push` 和 `srt::push` 什么都不告诉其所有者：RTMP 客户端在它认为重试也无法解决的拒绝或其发布者离开时永久结束，而 SRT 推流完全没有
重连也没有回调。

**证据。** 在 akio `d8d51f61` 中，`akio-media/src/rtmp/client.rs`：`RtmpClient::state`、`error` 和 `reconnects` 只能读取；`retryable`
在 `ClientError::Hub` 和凭据拒绝时结束客户端。`akio-media/src/srt/server.rs`：`push` 返回一个带 `is_connected` 但没有钩子的 `SrtSession`。

**建议的 API。** `RtmpClientConfig::on_state(Fn(ClientState, Option<&ClientError>))` 和 `SrtPushConfig { on_connect, on_close,
reconnect }`（或接受处理器的 `srt::push`），以及客户端发送的字节数（`RtmpClient::stats`）。

**akit 将如何使用。** 推送去掉其监视，从回调读取状态，为两种协议统计失败次数和字节数，并像 fit 一样按自己的退避重试因凭据被拒的 RTMP
目标。

## A301 引擎优雅关闭时结束 `H2Client`

**完成。** 已进入 akio 的 main 并锁定（自 `db34bfd7` 起，akio 的 `39663e59`）：`H2Client` 连接的 acceptor 在引擎优雅关闭时结束它（`GOAWAY(NO_ERROR)`，`is_open` 为 false，等待中的和新的请求以 `ClientError::Refused` 被拒绝，空闲时立即关闭，否则在最后一个流结束后关闭）。akit 的权宜做法（`EngineSlot::shutdown`、它遍历的 h2 池列表及其在 `akit run` 中的调用）已去掉；测试保留，并在 akio 的实现上通过。

**状态。** 已提出（2026-11-28）。akit 中的权宜做法：`akit run` 在关闭引擎前调用 `akit_upstream::EngineSlot::shutdown`，
关闭池的空闲 h2 连接（记录在[进度](progress.zh-CN.md)中）。

**问题。** 代理到 h2c 或 h2 上游的 `akit run` 每次停止都等满 `-shutdown-timeout` 并以 1 退出，尽管没有请求在进行：
池在监听器引擎上拨出的空闲 `H2Client` 在 `Engine::shutdown` 中保持打开，`Engine::wait` 一直等到 `Config::shutdown_timeout`
后才强制关闭它。akio 的 HTTP/1 客户端不会这样：它的 `DialAcceptor::on_shutdown` 立即关闭空闲的 keep-alive 连接，
忙碌的连接在响应到达后关闭。像 akit 的池那样保留连接以供后续请求使用的任何 `H2Client` 用户，都要在引擎关闭时付出整个超时。

**证据。** 在 akio `d8d51f61`（以及 `5297cdd0`），`akio-http/src/h2client.rs`：`impl Acceptor for H2Acceptor` 只有
`on_open`；`client.rs` 的 `DialAcceptor::on_shutdown`（那里的注释描述了同一症状，已为 HTTP/1 修复）。akit 的
`akit-upstream/tests/h2.rs` 中 `an_idle_connection_does_not_hold_the_engine_shutdown` 去掉权宜调用后可复现：关闭耗满 20 s 超时。

**建议的 API。** 不需要新 API：`H2Acceptor::on_shutdown` 设置连接的 `goaway` 标志（使 `H2Client::is_open` 为 false，
不再开始新流），发送 `GOAWAY(NO_ERROR)`，没有打开的流时立即关闭连接，否则在最后一个流结束后关闭（等待流的请求以
`ClientError::Closed` 失败，如同收到服务器的 `GOAWAY` 之后）。`H2Client::connect` 的 TLS 拨号也一样。

**akit 如何使用。** `EngineSlot::shutdown` 及其在 `akit run` 中的调用连同它遍历的 h2 池列表一起去掉；池已经不再使用不再
打开的连接（`H2Client::is_open`），并在其最后一个流结束后关闭它。

## A302 io_uring 上在接收窗口关闭时关闭的连接：对端永远收不到重置

**完成。** 已进入 akio 的 main 并锁定（自 `5893a0ed` 起，akio 的 `c9d70c2b`，ADR-188）：建议 (a)。io_uring 上的
`Conn::close` 对处理器从未拿到其输入的 TCP 连接（读暂停期间保留的、关闭之后读到的、或被仍在进行的接收取走的输入，后者使套接字
在其结束前保持打开）以 `SO_LINGER` 0 关闭，因此对端在 FIN 之后被重置，与 epoll 上相同；交付了全部输入的连接仍只以 FIN 结束。
akio-sys 新增 `reset_on_close(&TcpStream)`。akit 无需改动：`akit-handler/tests/fastcgi.rs` 的 `cut_connections` 在 gpu51 上单独运行，
io_uring 上 30 次通过 30 次，epoll 上 10 次通过 10 次。

**状态。** 已提出（2026-11-28）。akit 中没有权宜做法：它无法自己重置连接。在此问题存在期间，
`akit-handler/tests/fastcgi.rs` 的 `cut_connections` 在 io_uring 上会失败。

**问题。** akit 在响应中途放弃一个 FastCGI 连接时（其客户端离开了）调用 `Conn::close`。在 epoll 上应用立即知道：
它的下一次写被重置。在 io_uring 上，偶尔永远不会：仍在写响应的应用会阻塞，直到内核丢弃 akio 的孤儿套接字
（`tcp_fin_timeout`，默认 60 s）。每个在大文件下载中途离开的客户端都会让一个 PHP-FPM worker 被占用这么久。
fit（Go）没有这个问题：`net.Conn.Close` 关闭描述符，带有未读数据关闭的套接字会被重置。

**证据。** akio `d8d51f61`，gpu51（Linux，16 核）。`cut_connections` 单独运行，设置
`AKIO_TEST_BACKEND=uring AKIO_DEFAULT_BACKEND=uring`，23 次中失败 3 次、16 次中失败 1 次；epoll 上 60 多次中 0 次。
akit FastCGI 处理器的跟踪显示：在响应开始后 2 ms 内，h2 客户端的离开已被得知（`on_gone`），交换失败，
应用的连接已关闭（`Handler::on_close`）。四秒后，测试进程上的 `ss -tanie`：

- 应用的套接字：`CLOSE-WAIT`，Send-Q 3,909,600（`notsent`），最近 4.2 s 内 `rwnd_limited` 100%，持续定时器在探测零窗口；
- akio 这一侧：`FIN-WAIT-2`，Recv-Q 0，`ino:0`（孤儿，没有描述符），FIN-WAIT-2 定时器在 55 s。

也就是说，akio 在接收窗口关闭时发出了 FIN 而不是重置，而窗口再也没有打开。可能的机制，来自
`akio-uring/src/reactor.rs` 的关闭（`shutdown(Shutdown::Both)`，连接进入 graveyard，环提交后关闭其描述符，
内核自己的引用保持套接字）：关闭时仍在进行的接收在 shutdown 之后完成并取走了套接字排队的数据，因此最终关闭时
没有未读数据，不发送重置；而在 `SHUT_RD` 之后 Linux 不会为那次读取发送窗口更新（一旦设置 `RCV_SHUTDOWN`，
`tcp_cleanup_rbuf` 就跳过）。面对零窗口，应用只发送不携带新数据的窗口探测，所以孤儿套接字也不会重置它。
在 epoll 上没有进行中的读取：关闭时发现数据未读，于是重置。

**建议的 API。** 要么 (a) `Conn::close` 在 io_uring 上像在 epoll 上一样，重置一个收到了未交付数据的 TCP 连接：
在 shutdown 之前取消进行中的接收，或者把它迟到的数据算作未读（例如在丢弃了数据时，关闭描述符前设置 `SO_LINGER` 0）；
要么 (b) 提供显式的 `Conn::abort`，以重置方式关闭（`SO_LINGER` `{on, 0}`），供在流中途放弃连接的用户使用。
(a) 让 `close` 保持它在 epoll 上的含义；(b) 让代理有意地表达这一点。

**akit 如何使用。** 采用 (a)，akit 无需改动，`cut_connections` 在 io_uring 上通过。采用 (b)，FastCGI 处理器
（以及代理的上游连接）对响应结束前放弃的连接执行中止而不是关闭（`Exchange::fail` 以不复用方式释放它时）。

## A303 工作窃取下的联动背压

**完成。** 已进入 akio 的 main 并锁定（自 `2575a253` 起，akio 的 `ede91bbc`，ADR-190）。内存并不是被跨 worker 失效的背压占住的：
akio 验证了 `hold_reads`、`queued_bytes` 和 `on_drain` 无论由哪个 worker 运行连接都会生效（在每种调度下等待客户端的字节都低于
128 KiB）。原因是 akio-buf 的每线程缓存：一个线程每个大小类最多保留 64 个释放的缓冲区（每个线程约 21 MiB），而发送完整 64 KiB
片段的转发中，每个片段被释放它的线程放进池里；在工作窃取下 16 个 worker 都运行两个连接的轮次，每个最多保留 4 MiB，
16 × 4 MiB = 64 MiB。现在一个线程每个大小类最多保留 256 KiB（512 B 和 4 KiB 各 64 个，16 KiB 16 个，64 KiB 4 个，256 KiB 1 个；
每个线程合计约 1 MiB），没有 API 变化；akio 的 `tests/relay_memory.rs` 保证经 16 个线程的转发内存有界。akit 的监听器交给 akio 的默认
（工作窃取，下一个改动）时，akit-proxy 的 `stream_download` 在 gpu51 的 epoll 上单独运行 10 次中 10 次通过。akit 的权宜做法已去掉：`akit_runtime::scheduled` 及其调用删除，决定 91 已解决，akit 的监听器重新采用 akio 的默认调度。

**状态。** 已提出（2026-11-28）。修复之前 akit 中的权宜做法：其 TCP 和 Unix 域流监听器选择 `Scheduling::EventLoops`
（`akit_runtime::scheduled`），除非设置了 `AKIO_DEFAULT_SCHEDULING`，此时由 akio 决定（决定 91，记录在[进度](progress.zh-CN.md)中）。

**问题。** akio `db34bfd7` 把工作窃取（ADR-104）设为 epoll/kqueue 上 TCP 监听器的默认调度。在它之下，akit 的联动背压不再限制流式
转发占用的内存。akit-proxy 把响应流式发给慢速客户端，当客户端连接中等待的数据超过 `DOWNLOAD_PENDING` 时暂停上游连接的读取
（akit 的 `Download::hold_reads`，基于 akio-http 的 `ResponseBody::hold_reads`），在客户端的 `on_drain` 中恢复：客户端在 TCP 中等待，而不是在 akit 的内存中（规则 8）。在工作窃取下，
几乎整个响应体反而堆积在 akit 中。

**证据。** gpu51（Linux，16 核），akit 锁定到 `db34bfd7`，epoll。`akit-proxy/tests/stream.rs` 的 `stream_download`（向限速的
HTTP/1.1 客户端发送 64 MiB，采样进程的常驻内存，上限 `MAX_RISE` 16 MiB）在 `h2c=false length=true` 情形失败：传输 64 MiB 时
“resident memory rose” 51–59 MiB。单独运行：在 akio 的默认（工作窃取）下 6 次中 6 次失败；设置 `AKIO_DEFAULT_SCHEDULING=event-loops`
时 3 次中 3 次通过。在 io_uring（只有事件循环）上整个工作区通过。

**建议的 API。** 不需要新 API：在工作窃取下，`Conn::hold_reads(true)`（以及 akio-http 客户端在其上构建的 `ResponseBody::hold_reads`）
无论由哪个 worker 运行，都从下一轮起停止读取该连接；写入一侧的 `queued_bytes`/`on_drain` 像在事件循环上一样报告尚未写出的字节，
使得从另一个连接的回调（客户端的连接，在另一个 worker 上）设置的暂停在下一次读取之前生效。akio 中一个在不同 worker 上的两个连接
之间转发、内存有界的测试可以保持这一点。

**akit 如何使用。** `akit_runtime::scheduled` 连同决定 91 一起去掉：akit 的监听器重新采用 akio 的默认调度，`stream_download` 在其下通过。

## A305 节奏控制看得见的 WebSocket 迟到队列

**完成。** 已进入 akio 的 main 并锁定（自 `2575a253` 起，akio 的 `b238a1d7`，ADR-189），按建议实现。在普通会话上，`queued_bytes`
加上迟到队列的字节（在读取中询问时还包括处理器的批次）；持有迟到字节时设置的 `on_drain` 在它们和连接的队列都写出后才运行；
`LATE_MAX` 去掉了，迟到字节、批次的预留（最多 64 KiB）和连接的队列合起来不超过连接的 `max_queued_bytes`，超过时发送以 `Overloaded`
被拒；批次和迟到字节以已接纳的方式排队，只会被已在关闭的连接拒绝，因此发送返回了 `Ok` 的内容不会被丢弃。akit 无需改动：
控制台套接字的闸门现在会在迟到队列填满时暂停控制台的读取。akit-tunnel 的 `tests/console.rs` 中的 `large_transfers_both_ways`
在 gpu51 上同时运行六份、每个后端 240 次：epoll 上 240 次中 0 次失败，io_uring 上 240 次中 0 次（此前为 6–17 次和
20–25 次）；单独运行时 50 次中 0 次和 50 次中 0 次。发送被拒的处理保留，用于其他原因导致的发送失败。

**状态。** 已提出（2026-11-28）。没有能让传输继续的权宜做法：akit 在发送被拒时结束加密的 WebSocket，而不是跳过一条消息的编号，
使失败如实说明原因；在 akio 实现之前，akit-tunnel 的 `tests/console.rs` 中的 `large_transfers_both_ways` 仍会偶尔失败。

**问题。** 在 akio-ws 中，基于 TCP 且没有压缩的服务端 WebSocket 是“普通的”（plain，`session.rs`，自 `26b811df` 起）：当其 I/O 线程
处于 `on_data` 中时，其他线程发送的内容进入迟到队列（`TxShared::late`），在批次结束时发给连接。节奏控制看不见这个队列：
`WsSender::queued_bytes` 和 `on_drain` 只报告连接自己的发送队列，而它此时往往是空的。按 `queued_bytes` 为生产者控制节奏的转发
（规则 8；akit 的控制台套接字把控制台连接读到的内容加密后送入 WebSocket，`queued_bytes` 超过 256 KiB 时暂停其读取）永远不会暂停，
而迟到队列一旦超过 `LATE_MAX`（4 MiB），发送就以 `Overloaded` 失败，远早于连接自己的上限（64 MiB）。加密通道不能丢失消息：
每条消息的编号就是它的 AES-GCM nonce，对端此后的消息都无法解开。此外，`end_batch` 用 `let _ = self.conn.send(..)` 发送迟到的字节：
如果连接拒绝它们（超过 `max_queued_bytes`），发送时返回了 `Ok` 的消息会被悄无声息地丢弃。

**证据。** gpu51（Linux，16 核），`large_transfers_both_ways`（24 MiB 经 web 代理到回显控制台再回来，两个方向同时进行），同时运行
六份测试，每个后端 240 次，临时记录 hub 发送失败和代理解密失败。在 akit `c5945e48`（akio `d8d51f61`）上：io_uring 240 次中 25 次失败，
epoll 240 次中 17 次。在 akit `b654b361`（akio `db34bfd7`）上：io_uring 240 次中 20 次，epoll 240 次中 6 次。在 akit `deabe4bd`
（akio `5893a0ed`）上：io_uring 240 次中 21 次，epoll 240 次中 13 次；单独运行时 50 次中 3 次和 50 次中 1 次。所以不是这一范围内的
akio 改动带来的（akio-ws 的迟到队列更早就有）。每次失败中，hub 的 `WsSender::send_binary` 都返回了 `Overloaded`，而 `queued_bytes()`
为 0（迟到队列已满，连接的队列为空），随后代理记录了一条无法解开的消息；通过的运行中没有被拒的发送。

**建议的 API。** 不需要新 API：在普通会话上，`queued_bytes` 包含迟到队列的字节，`on_drain` 在迟到队列和连接的队列都为空后才运行
（批次持有迟到字节时不立即运行）；迟到队列的上限是连接的 `max_queued_bytes` 剩下的部分，使按 `queued_bytes` 控制节奏的发送者永远
碰不到它；`end_batch` 无法排入队列的迟到字节使连接失败（如同 abort），而不是消失。

**akit 如何使用。** akit 不需要改动：控制台套接字的闸门（`akit-tunnel/src/pace.rs`）届时会在迟到队列填满时暂停控制台的读取，
`large_transfers_both_ways` 在负载下也能通过。发送失败的处理保留，用于其他原因导致的发送失败。

## A306 在进程内构造的请求，由 Service 回答

**状态。** 已在 akio 的 main（`e28f7d08`，akio 的
ADR-194），尚未固定。`akio_http::serve_local(&service, req: Request,
reply)`（以及为调用 `detach_to_pool` 的处理器准备的 `serve_local_with(..,
Some(pool), ..)`：传入链接连接的 `ConnInner::execute`；没有时以 503
应答）在调用线程上为调用方构造的 `Request`（`Request::new` 及其
`headers`、`body`、`peer`）运行处理器；`reply` 恰好调用一次：立即给出的或经
`Detached`/`Suspended` 给出的响应，无人应答时为 500，流式响应连同 trailer 收集为整体，文件
body 读入。流式服务把 body 作为一个分块收到。自
`14866da8` 起已固定并使用：回环一跳（`linkmember::loopback_api`）已去掉（2026-11-28 提出，I139b）。

**问题。** NAT 之后的成员拨号连接其管理端（fit 的 I149），管理端对其 Admin API 的调用以消息的形式经该 WebSocket 到达：方法、路径、
头字段和请求体。fit 在进程内调用其 Admin API 的 `http.Handler` 回答它们（`admin.LinkAPI`）。akit 的 Admin API 是一个
`akio_http::Service`，其处理器接收只有 akio-http 为从连接上读到的请求才会构造的 `Context`：无法为进程内构造的请求运行它。

**建议。** `akio_http::serve_local(&service, LocalRequest { method, path, query, headers, body, peer }, reply: impl FnOnce(Response) + Send)`
（或同样的 `Context::local`）：处理器像对完整读到的请求那样运行，`ctx.body()` 即给出的请求体，`ctx.respond` 以及分离后回答的
`respond` 只调用一次 `reply`，既不回答也不分离的处理器像现在一样以 500 回答。流式请求体（`BodyMode::Stream`）可以把整个请求体作为
一个分块再加结束交付。

## A311 每个状态码的原因短语

**状态。** 已完成：已在 akio 主线并已固定（自 `659417fd` 起，2026-11-28）。在 I163 中请求。

**问题。** `akio_http::message::reason` 认识 34 个状态码，其余写作 `Unknown`。akit 的 Admin API 对过期的 `If-Match` 回答
`412 Unknown`，对缺少它的 reconcile 回答 `428 Unknown`，助手被拒绝的应用回答 `422 Unknown`；fit（Go 的 `net/http`）写的是
`412 Precondition Failed`、`428 Precondition Required` 和 `422 Unprocessable Entity`。客户端读的是状态码，所以没有东西坏掉；
浏览器开发者工具和日志显示 `Unknown`。

**建议。** 采用 Go 的 `http.StatusText` 的表（RFC 9110 及已登记的扩展）：增加 102、103、203、205、207、208、226、300、305、402、
406、407、410、412、416、418、421、422、423、424、425、428、451、506、507、508、510 和 511；只有 Go 也不命名的状态码才写 `Unknown`。

**akit 如何使用。** akit 无需改动。


## A312 akio-socks 的中继半关闭

**问题。** akio 的 ADR-191 第三阶段（`d0fd5f47`）为 `Handler` 增加了 `on_eof`，为 `Relay` 增加了 `eof`，使中继在已中继的
数据之后把一侧的流结束作为 FIN 传给另一侧，同时继续传送另一侧的回复；`akio::relay::Peer` 覆盖 `on_eof` 来做到这一点。
akio-socks 的中继没有使用 `Peer`：HTTP/1 CONNECT 的隧道是 `RawHandler`，它没有 `on_eof`；SOCKS 会话及其上游
（`SocksSession`、`Upstream`）保留默认实现。因此发送请求后半关闭的客户端（如 `nc -N`，或 CONNECT 代理后的
HTTP/1.0 客户端）会丢失回复：两侧在它的 FIN 处都关闭了。

**证据。** 在 akio `14866da8` 的 `akio-socks/src/lib.rs` 中，`impl RawHandler for Tunnel`、`impl Handler for
SocksSession` 和 `impl Handler for Upstream` 都没有定义 `on_eof`；`akio-http/src/raw.rs` 的 `RawHandler` 也没有可定义的
`on_eof`。akit 的 `crates/akit-handler/tests/forward_proxy.rs` 中 `half_closed_client_gets_the_reply`（在此之前被忽略）
收到 4 MiB 中的 0 字节。

**建议的 API。** `RawHandler::on_eof`（默认：关闭，与现在相同），akio-socks 的隧道、SOCKS 会话和上游在各自的
`on_eof` 中调用 `Relay::eof`，受 `RelayConfig::half_close`（或 `ProxyConfig::half_close`）控制。

**akit 如何使用。** forward_proxy 的 CONNECT 和 SOCKS 监听器直接受益；被忽略的测试开始运行。
## A313 媒体中心告知流的名额已空出

**状态。** 完成：已在 akio 主线并已固定（自 `575ab8fe` 起，2026-11-29，akio 的 ADR-198）：`HubConfig::on_stream_removed`。2026-11-29 提出（决定 043 的未决之处）。

**问题。** akit 的频道向 streaming 角色的媒体中心发布。被已满的媒体中心拒绝（`HubError::Limit`，
`HubConfig::max_streams`）的频道等待被告知可以再试，从不靠定时器（规则 1 的精神，决定 043；fit 每 5 秒
重试）。媒体中心会告知发布者离开（`on_unpublish`），但流的名额在没有发布者离开时也会空出：在没有发布者的
路径上等待的播放者放弃时，以及发布者已离开的流的最后一个播放者离开时，而 `on_unpublish` 触发时名额仍被占用。
这样的频道只能等重载或 Admin API 的 start。

**建议。** `HubConfig::on_stream_removed: Option<PathHook>`：流离开流表后以路径调用，调用时不持有媒体中心的
任何锁。

**akit 如何使用。** streaming 角色把它设为与 `on_unpublish` 相同的频道钩子（`channels::unpublish_hook`）：
每个在等待其流或等待名额的频道都在其时钟线程上重新认领。测试 `channels::tests::hub_full_waits_for_a_slot`。

## A314 设置和读取套接字的缓冲区大小（akio-sys）

**状态。** 完成：已在 akio 主线并已固定（自 `a7ef6314` 起，2026-11-29）：`akio_sys::set_buffer_sizes(&impl AsFd, Option<usize>, Option<usize>)` 和 `akio_sys::buffer_sizes(&impl AsFd) -> io::Result<(usize, usize)>`。2026-11-29 提出。

**问题。** akit 中对端停止读取的测试（WebSocket 的洪泛、升级请求的大响应拒绝、助手的聊天和 MCP 结果、四层中继、
隧道的控制台）发送许多兆字节，并期望 akit 让写入方停下。Linux 会把 TCP 套接字的发送缓冲区自动调大到
`net.ipv4.tcp_wmem[2]`，与对端无关；接收缓冲区随应用读取自动调大到 `tcp_rmem[2]`：gpu51 上各为 16 MiB，
一旦主机内存压力不再让缓冲区保持很小，这些测试在两种后端上单独运行也会失败。测试只能通过设置大小来约束它自己的
套接字，而 akit 没有 `unsafe` 来调用 `setsockopt`（规则 14）。

**证据。** 在 gpu51 上，回环连接中向不读取的对端发送的一方吸收了 16.6 MB，即使接收方的 `SO_RCVBUF` 固定为
64 KiB；发送方的 `SO_SNDBUF` 固定为 64 KiB 时为 0.45 MB，两端都固定时为 0.27 MB。akio 自己的对端停滞测试也
以同样方式修复（akio `c1d16e4c`）。

**建议。** akio-sys 中的安全封装：设置套接字的发送和接收缓冲区大小（各自在给出时设置），并读回内核取用的值
（Linux 会把大小翻倍，并以 `wmem_max` / `rmem_max` 为上限）。

**akit 如何使用。** 只在测试中：`crates/akit-listener/tests/support/stall.rs` 把对端停滞测试拥有的每个套接字
（它的客户端、替身服务的监听器（在 Linux 上接受的连接继承其大小）以及 macOS 上接受的套接字）固定为 64 KiB，
并用从 `/proc/sys/net/ipv4/tcp_wmem` 和 `tcp_rmem` 读出的自动调整上限（其他系统为 8 MiB）约束 akit 自己的
套接字可能持有的量。akit 的数据面不设置其套接字的大小。

## A320 种子的顺序下载，以及它已有的每个文件的字节数

**状态。** 由 akit 为 I157 提出（2026-11-29）。**完成。** 已在 akio 的 main 并已固定（自 `9b58364a` 起），akio 的 ADR-199：`Torrent::set_sequential`、`is_sequential` 和 `AddOptions::sequential` 在读取等待的分片和高优先级文件的分片之后按顺序选取需要的分片（被 choke 时仍取对方的 allowed-fast 分片）；`Torrent::pieces()` 与 `Torrent::file_progress()` 给出已有的分片和每个文件已有的字节数。客户端角色使用它（2026-11-30）：Admin API 在添加和 PATCH 时接受 `sequential`，与 fit 一样保存在 `torrents.json` 中，501 已移除；种子运行时 `/bittorrent/torrents/{id}/files` 给出每个文件的 `completed`。

**问题。** fit 的客户端可以按要求依次下载种子的分片（`sequential`，保存在 `torrents.json` 中；fib 的 `Torrent.SetSequential`），其 Admin API 列出每个文件已有的字节数（fib 的 `File.BytesCompleted`）。akio-bittorrent 的 A287 提供了优先请求所读分片的 `Reader` 和文件优先级，但没有按顺序而不是最稀有优先选择分片的模式，也无法读出种子已有哪些分片。

**证据。** 在 akio `575ab8fe` 上，`crates/akio-bittorrent/src/client/mod.rs`：`Torrent` 有 `set_file_priorities`、`reader` 和 `stats`（`pieces_have`，一个计数），没有顺序模式，也没有位图或按文件的进度。

**建议的 API。** `Torrent::set_sequential(bool)`（以及 `AddOptions::sequential`），按顺序选择想要的分片；`Torrent::file_progress() -> Vec<u64>`（按 `Info::files` 顺序给出每个文件已有的字节数）或 `Torrent::have() -> Vec<bool>`。

**akit 如何使用。** Admin API 添加和 PATCH 时的 `sequential`，像 fit 一样保存在 `torrents.json` 中；`/bittorrent/torrents/{id}/files` 中每个文件的 `completed`。

## A326 akio-regex 中 Go 的正则表达式语法：Unicode 类和 POSIX 类、`\Q...\E`

**状态。** akit 为 I159 请求（2026-11-29）。**完成。** 已在 akio 的 main 并已固定（自 `2c175238` 起），akio 的 ADR-200：`\p{Name}`、`\pL`、`\P{...}` 和 `\p{^...}`，名称及其匹配方式与 Go 相同（通用类别及其别名、按 Script 属性的文字、`Any`、`ASCII`、`Assigned`；在 `(?i)` 下先折叠再取反），方括号中 Go 的 14 个 POSIX 类（含义为 ASCII），`\Q...\E` 和八进制转义（`\0` 或两到三位数字；单独的 `\1`–`\7` 作为反向引用仍被拒绝）；测试的期望值由 Go 1.27 打印，差分模糊测试目标随之扩展。Unicode 数据为 16.0 版，Go 1.27 为 17.0 版。akio 日志过滤器和路由所用模式上的 `is_match` 与之前相同（同次运行 A/B，0.925–1.023 倍）。akit 使用它（2026-11-30）：含这些语法的 `re:` 模式能够加载，与 fit 相同。

**问题。** fit 的 RSS 规则（`patterns`、`exclude`）在 `re:` 之后接受 Go 的正则表达式（`config.TitlePattern`，
`regexp.Compile("(?i)" + re)`）。Go 的 RE2 语法有 Unicode 类（`\pL`、`\p{Han}`、`\p{Greek}`、`\PL`）、方括号中的
POSIX 类（`[[:alpha:]]`、`[[:^digit:]]`）、`\Q...\E` 字面文本和八进制转义（`\101`）。动漫和其他非拉丁文订阅源的
标题常用 `\p{Han}` 之类匹配。akio-regex 读取的是 `regex` crate 语法的一个子集，这些都没有。

**证据。** 在 akio `575ab8fe` 的 `crates/akio-regex/src/parse.rs` 中：Perl 类、断言和字符转义之外的转义报
"unsupported escape (Unicode classes, backreferences and other assertions are not supported)"；`[[:` 报
"nested and POSIX classes are not supported"。akit 的 `title_patterns` 测试和 `bittorrent::tests::rss_checks`
显示了这一拒绝。

**建议的 API。** 没有新的 API，只是语法：`\p{Name}`、`\pL` 及其否定，覆盖 Go 的 `unicode` 表所列的通用类别和
文字（像 `tables.rs` 保存大小写折叠那样做成表）；方括号类中的 POSIX 类，含义与 Go 一样为 ASCII；`\Q...\E`；
`\0`–`\377` 八进制；差分模糊测试目标随之扩展。

**akit 如何使用。** `akit_config::bittorrent::title_pattern` 像现在一样编译规则的 `re:` 模式：fit 接受的每个模式
都能加载，参考文档中写明的拒绝随之去掉。

## A327 在实例池的单个任务运行时停止它

**已完成。** 已在 akio 的 main 并自 `fabefd7a` 起固定（代码 `bf36e27d`，akio 的 ADR-218）：`submit` 和
`submit_to` 返回 `JobHandle`（`interrupt`、`is_interrupted`）；`interrupt()` 触发任务预算在池的中断之外接受的
中断，因此运行中的调用被单独停止，仍在等待的任务则不运行即被取出，以 `JobError::Interrupted` 失败
（`PoolStats::withdrawn`）。`SyncPool::run_many` 保留其调用的句柄，在管道的 `Ctx` 结束时中断它们；临时方案
（由会等待的宿主函数检查的 `Call::stop`）已移除，`sync_abi_cancel` 断言池随即空闲，没有调用运行到截止时间。

**状态。** akit 为 I172 请求（2026-11-29）。在此之前，同步管道在其 `wasm` 连接器的调用运行时停止，会立即
不再等待该调用，调用中会等待的宿主函数（HTTP 响应、`sleep`）一旦检查就返回；而不调用宿主、只在计算的插件
会一直运行到截止时间（`timeout`，连接器默认 30 秒），其实例在此期间被占用，直到管道释放其模块时关闭池才
中断它。

**问题。** fit 在 Go 的 context 下运行每次同步插件调用：停止的管道取消它，wazero 立即停止客户端
（`TestSyncABICancel`）。akio-wasm 的 `InstancePool` 给任务的是池的预算：调用的截止时间和槽位的中断，而后者
只有 `close` 会触发；任务无法被单独停止，自己构造预算的任务又会失去池的中断。

**证据。** 在 akio `a7ef6314` 的 `crates/akio-wasm/src/pool.rs` 中：`serve` 把 `p.budget` 设为
`Budget::deadline(now + call_timeout).with_interrupt(&interrupt)`，即槽位的句柄；`submit` 返回 `()`；`Budget`
只接受一个 `InterruptHandle`。akit 的 `crates/akit-sync/src/wasm/pool.rs`（`run_many`、`run`）和
`wasm::tests::abi::sync_abi_cancel` 展示了临时方案。

**建议的 API。** `InstancePool::submit` 返回带 `interrupt()` 的 `JobHandle`，在调用运行时触发其中断（在等待时
则不运行就丢弃）；或让 `Budget` 接受多个中断，使任务能在池的中断之外加上自己的。

**akit 如何使用。** 管道的 `Ctx` 结束时，`SyncPool::run_many` 中断正在运行的调用，使停止的管道无论客户端在做
什么都能立即释放其插件的实例。

## A328 在已建立的连接上开始 TLS 握手（STARTTLS）

**已完成。** 自 `1174dbf2` 起在 akio 的 main 上并已固定（akio 的 ADR-201）：`akio_tls::BlockingTls<S: Read +
Write>`（`client`、`handshake`、`info`、`close`、`get_ref`、`get_mut`、`Read`、`Write`）在调用方线程上基于阻塞
传输运行 TLS 客户端，即建议中的备选方案；连接器在明文交换之后用它包装 `akit-sync-net` 的 `Io`。

**状态。** akit 为数据库和消息系统的同步连接器请求（2026-11-30）（I179 MySQL、I184 PostgreSQL、I190
MongoDB 的、I191 Kafka、I203 NATS、I206 SQL Server 的 TDS）。在此之前，`akit-sync-net` 只从连接的第一个字节
起拨 TLS，协议以明文开始的连接器把 `tls` 作为暂不支持拒绝，并写明本请求。

**问题。** MySQL 和 PostgreSQL 的客户端先以明文发送请求（MySQL 在服务端问候之后发 `SSLRequest`；PostgreSQL
发 `SSLRequest` 代码，服务端答 `S`），然后在同一套接字上运行 TLS；NATS 在 TLS 之前以明文发送 `INFO`，除非
服务端要求先做 TLS；SQL Server 在切换之前把握手放在 PRELOGIN 包里。akio 的 TLS 从连接开始就包装 acceptor
（`Tls::client`），所以客户端无法在明文读写之后再开始 TLS。

**证据。** akio `2c175238` 的 `crates/akio-tls/src/lib.rs`：`Tls::client(config, server_name, inner)`
包装 acceptor，其处理器从 `on_open` 起看到明文；`crates/akio-tls/src/stream.rs` 是基于任意 `Read + Write` 的
阻塞 TLS 流，标明“不是公开 API”；`akio_core::Conn` 无法在活动连接上安装 TLS 传输。

**建议的 API。** `Conn::start_tls(&self, config: ClientConfig, server_name: &str, done: impl
FnOnce(Result<TlsInfo, Error>))`，用在其处理器已消费完明文字节的客户端连接上：尚未读取的字节属于握手，握手
在连接的 I/O 线程上运行，从 `done(Ok)` 起 `on_data` 收到明文、`send` 加密（若顺带可得，再加上带
`ServerConfig` 的服务端 `start_tls_server`）。或者一个公开且经过审查的 sans-io `akio_tls::ClientSession`
（输入密文，取出明文和要发送的记录），由调用方在明文连接上驱动。

**akit 如何使用。** `akit-sync-net` 的 `Stream::start_tls`：MySQL 和 PostgreSQL 客户端发送 `SSLRequest`，
调用它，然后以加密方式继续握手的包，`verify-full` 指名的服务端由 akio-x509 检查；其他连接器同理。

## A329 用 OAEP 做 RSA 加密

**已完成。** 自 `476a6c28` 起已固定：akit-sync-mysql 的 `caching_sha2_password` 和 `sha256_password` 用服务端的公钥
（给定的，或在允许时向服务端要来的）以 `encrypt_oaep(Sha1, ..)` 加密密码，与 fit 相同；无 TLS 时拒绝它们的临时
措施已移除。

**状态。** akit 为 I179（MySQL 客户端）请求（2026-11-30）。**已在 akio 的 main**（自 `476a6c28` 起），akio 的 ADR-203：`rsa::PublicKey::encrypt_oaep(hash, msg, label)` 和 `max_oaep_len`、
`rsa::PublicKey::from_pem`（`PUBLIC KEY` 或 `RSA PUBLIC KEY`）和 `from_spki_der`、`rsa::PrivateKey::decrypt_oaep`（任意 `HashAlg`，MGF1 使用同一散列；与 Go 的 `rsa.EncryptOAEP` 逐字节对照，并通过 Wycheproof 的 OAEP 向量）。
在 akit 移动固定版本之前，`caching_sha2_password` 和
`sha256_password` 的完整认证只能在 TLS（A328 之后）或 Unix 套接字上进行，没有它们时失败并写明本请求；快速路径
（服务端已缓存的密码）和 `mysql_native_password` 可用。

**问题。** 没有 TLS 时，MySQL 的 `caching_sha2_password` 完整认证把密码与 scramble 异或后，用服务端的 RSA 公钥
加密发送（`RSA_PKCS1_OAEP_PADDING`：OAEP 配 SHA-1 和 MGF1-SHA-1；从 MySQL 8.0.5 起客户端也可用 SHA-256 的），
公钥由服务端或配置以 PEM SPKI（`-----BEGIN PUBLIC KEY-----`）给出。akio-crypto 的 RSA 只验证签名。

**证据。** akio `2c175238` 的 `crates/akio-crypto/src/rsa.rs`：`PublicKey` 有 `verify_pkcs1v15` 和
`verify_pss`，没有加密；`pkey.rs` 的 `PublicKey::from_spki_der` 读取 SPKI。fit 的
`sync/mysql/wire/auth.go` 使用 Go 的 `rsa.EncryptOAEP(sha1.New(), ...)`。

**建议的 API。** `akio_crypto::rsa::PublicKey::encrypt_oaep(&self, hash: HashAlg, msg: &[u8], label:
&[u8]) -> Result<Vec<u8>, Error>`，随机数取自 akio 的，并能从读自 SPKI（PEM 经 `pem`）的 `pkey::PublicKey`
取出 RSA 公钥。

**akit 如何使用。** `akit-sync-mysql` 的认证用 `server_public_key` 指名的公钥，或在设置了
`allow_public_key_retrieval` 时向服务端要来的公钥加密密码，与 fit 一样。

## A330 LZ4 和 Snappy

**状态。** 由 akit 为 I191（Kafka 客户端）和 I204（Pulsar）请求（2026-11-30）。**已在 akio 的 main**（自 `0ef477b1`
起，文档 `34b664c4`），akio 的 ADR-204：新增两个 crate，`akio-lz4`（`compress_frame` 写出 Kafka 的独立 64 KiB 块，
`decompress_frame` 读取 `lz4(1)` 的任何帧：64 KiB 到 4 MiB 的块、链接块、内容大小、块与内容校验、可跳过帧；
`compress_block`、`decompress_block`、`compress_block_bound`、`xxh32`）和 `akio-snappy`（`compress`、`decompress`、
`decompressed_len`、按 snappy-java 的 32 KiB 分块的 `compress_xerial`、读原始或分帧的 `decompress_any`），与
lz4 1.11.1 和 klauspost/compress 的输出对照，并以 `lz4_flex` 和 `snap` 做差分模糊测试。**已固定**在 `34b664c4`：
Kafka 的批次以 `lz4`（目标的默认值，与 fit 相同）和 `snappy` 写入和读取（I191），已对 Kafka 3.9 和 Redpanda 验证。

**问题。** Kafka 的记录批次（magic 2）在属性中写明编解码器：gzip、snappy、lz4 或 zstd，客户端无论生产者选了哪种
都要能读出这四种；`lz4` 是 fit 目标的默认值。Kafka 的 LZ4 是 LZ4 帧格式（带 xxHash32 头校验，块可独立或相连，块
校验和内容校验可选）；其 Snappy 以 xerial 的分帧写出（snappy-java 的 `SnappyOutputStream`：魔数头和带长度前缀的
原始块），读取时原始格式和分帧都要支持。Pulsar 用原始 LZ4 块、原始 Snappy、zlib 或 zstd 压缩消息载荷。akio 有
DEFLATE、zstd 和 Brotli，没有 LZ4，也没有 Snappy。

**证据。** 在 akio `2c175238` 的 `crates/` 中：akio-deflate、akio-zstd、akio-brotli；没有 LZ4 或 Snappy。fit 的
`sync/kafka/wire/lz4.go` 和 `lz4block.go` 在 fit 中写出了它们（约 300 行：帧格式和 xxHash32），其 Snappy 来自
klauspost/compress；`sync/pulsar/wire` 用同一套 LZ4 块代码。

**建议的 API。** 与 akio 的其他编解码器一样的两个 crate，安全 Rust，无依赖：`akio-lz4` 提供
`compress_frame(data) -> Vec<u8>`（独立的 64 KiB 块，与 fit 写的一样）、`decompress_frame(data, limit) ->
Result<Vec<u8>, Error>`（任意块大小、相连的块、存在时校验各项校验和，`limit` 在分配前限制输出）、
`compress_block(data)`、`decompress_block(data, out_len_limit)` 和 `xxh32`；`akio-snappy` 提供 `compress(data)`、
`decompress(data, limit)`（原始格式）、`compress_xerial(data)` 和 `decompress_any(data, limit)`（原始格式或 xerial
分帧）。

**akit 如何使用。** `akit-sync-kafka` 像 fit 的客户端一样读写 Kafka 的每种编解码器，`akit-sync-pulsar` 读写 Pulsar
的 LZ4 和 Snappy 载荷。

## A331 akio-crypto 中的 MD4

**状态。** 由 akit 为 I206b（SQL Server 以 NTLMv2 进行的 Windows 登录）提出（2026-11-30）。自 `b59aedfa` 起已在
akio 的 main，akio 的 ADR-202：`akio_crypto::hash::Md4`，形状与 `Md5` 相同。akit 随使用它的 I206b 固定该版本；在此
之前 I206 的 TDS 编解码自带一个私有 MD4，标记为本请求的临时方案，以 RFC 1320 的向量校验。

**问题。** NTLMv2 的密钥从 NT 散列开始，即 UTF-16LE 密码的 MD4（MS-NLMP，NTOWFv2），fit 取自
`golang.org/x/crypto/md4`。akit 不自己写密码学代码（规则 21），而 akio-crypto 只有 MD5，没有 MD4。

**证据。** 在 akio `1174dbf2`，`crates/akio-crypto/src/hash/mod.rs` 导出 SHA-1、SHA-2、MD5、BLAKE2b 和 SHAKE，
没有 MD4；fit 的 `sync/mssql/wire/ntlm.go` 导入 `x/crypto/md4`。

**建议的 API。** `akio_crypto::hash::Md4`，带 `new`、`update`、`finalize`、`digest` 和 `Hash` trait，与 `Md5` 相同。

**akit 将如何使用。** `akit-sync-mssql` 的 NTLMv2（`wire/ntlm.rs`）用它对密码求散列，并去掉自带的 MD4。

## A332 HTTP/1 客户端中的 `Expect: 100-continue`

**已完成。** 自 `6c62a356` 起已固定（akio 对 ADR-209 服务端部分的修复：分离或挂起的处理函数，如 akit 反向代理在向上游
流式发送请求体时那样，仍会收到 `100`，由 `h1_expect_100_continue` 检查）：`akit-sync-doris` 设置 1 秒的
`expect_continue_timeout`，因此 FE 的 `307` 先于请求体到来，请求体只发送一次，发往 BE（替身 FE 的测试断言它收不到
请求体）；下文的临时方案已移除。

**状态（固定之前）。** 自 `915182c5` 起已在 akio 的 main（akio 的 ADR-209）：`ClientOptions::expect_continue_timeout` 和 `ClientRequest::expect_continue_timeout(d)`；请求体整体给出且带 `Expect: 100-continue` 的请求先发请求头，暂扣请求体直到收到 `100 Continue` 或等待结束；若先收到最终应答（如 `307`），请求以它结束，请求体不发送，连接关闭，因此被重定向的导入只发送一次请求体。流式请求体和 `H2Client` 不等待。akio 的服务端现在对根据请求头直接作答的流式处理函数不发送 `100`。由 akit 为 I209（Doris 和 StarRocks 的 Stream Load）提出（2026-11-30）。临时方案随固定一并移除：此前 `akit-sync-doris` 发送 FE 要求的 `Expect: 100-continue`，并立即发送请求体，因此经 FE 的
导入会把请求体发送两次。akio 的重定向策略仍会在重定向到其他源时丢弃 `Authorization`（无法关闭），因此目标仍自己
带凭据跟随 FE 的 `307`；临时方案只是请求体的两次发送。

**问题。** Stream Load 先发到 FE，FE 不读请求体就以 `307` 应答一个 BE 的地址；客户端再把请求发给 BE。带
`Expect: 100-continue` 时，客户端只先发请求头，收到 `100 Continue` 之后才发请求体，于是一次最多
`max_request_bytes`（16 MiB）的导入只在网络上传一次。akio 的客户端无论该请求头如何都随请求头发送请求体，因此每次
经 FE 的导入都把请求体发送两次，FE 也必须读取（或丢弃）它不需要的请求体。

**证据。** 在 akio `34b664c4`，`crates/akio-http/src/client.rs` 跳过 1xx 中间应答，没有等待 `100 Continue` 的逻辑
（不处理 `Expect`）；fib 的客户端有 `ExpectContinueTimeout`（`fib/http/client.go`），fit 的 doris 目标经
`sync/internal/fibrest` 依赖它。

**建议的 API。** `ClientOptions::expect_continue_timeout: Option<Duration>`（或
`ClientRequest::expect_continue(Duration)`）：对带请求体和 `Expect: 100-continue` 的请求，先发请求头，保留请求体直到
收到 `100 Continue` 或超时（超时后发送，同 Go）；先收到最终应答时，以该应答结束请求，不发请求体，并按请求体的状态
关闭或保留连接。

**akit 将如何使用。** `akit-sync-doris` 的连接设置它（一秒，fib 的默认值），被 FE 重定向的导入只把请求体发送一次，
发给 BE。

## A333 供网关处理器使用的 akio-webdav

**已完成。** 自 `d95e4294` 起已在 akio 的 main 并已固定（akio 的 ADR-232）；`webdav` 处理器（I216）使用它。由 akit
为 fit 的 WebDAV 系列（I216-I221）提出（2026-12-03）。

**问题。** fit 的 `webdav` 处理器是 fib 的 `webdav.Handler` 加上 fit 向 fib 要的字段（A105-A109）：带超时的有界线程池
`Offload`、`ReadOnly`、`Hide`、`NoListing`、`MaxXMLBytes`、`MaxPropfindResponses`、`MaxLocks`、在流式请求体其余部分到来
之前就答复的 `MaxPutBytes`、`Principal`（锁属于其用户）、`OnPut`、`MemLS.SetMaxLocks`/`Len`、可能不可用的调用者自建
`LockSystem`，以及用于用户家目录的 `Dir.Sub`。akio-webdav 一个都没有：请求跑在引擎的逻辑池上、等待没有上限，锁是私有
的表，状态随一个 `WebDav` 值生灭，并且总是提供访问控制、版本控制和 `SEARCH`，而 fit 的处理器不提供这些。

**证据。** 在 akio `07e21ec2`，`crates/akio-webdav/src/dav.rs`：`Service::call` 用不带超时的 `detach_to_pool`；
`lock.rs` 的 `LockManager` 是 `pub(crate)` 且没有上限；没有只读、隐藏名字、目录列表、XML 或 PROPFIND 上限的选项；
`Inner::fresh` 让重新配置的服务器得到全新的状态。

**建议的 API。** `WebDav` 上：`pool(Arc<Pool>, wait)` 与 `on_refused`、`read_only`、`hide`、`listing`、`max_xml_bytes`、
`max_propfind_responses`、`extensions(false)`、`principal`、`on_put`、`lock_system(Arc<dyn LockSystem>)` /
`mem_locks(Arc<MemLocks>)` 及公开的 `LockSystem` trait 和 `Lock`、`NewLock`、`LockError`，以及 `state()` /
`with_state(DavState)`。akio 实现的内容见 ADR-232。

**akit 将如何使用。** `webdav` 处理器按 fit 的参数构建 `WebDav`，每个 `disk_io_timeout` 一个池，设 `extensions(false)`；
持有者是中间件放行的用户（I217）；每个根目录的共享在重载之间保留其状态和 `MemLocks`，交给该目录的每个处理器（I218）；
`shared_locks` 是基于 Redis 的 `LockSystem`（I220）；`library` 是基于媒体库目录的 `FileSystem`（I221）。

## A334 HTTP/1 `max_chunks` 与 HTTP/2 令牌桶重置限速

**状态。** 已提出（2026-12-25），用于 I222。**已完成**：已在 akio 主干落地并固定版本（`901df953`，
2026-12-27）：`HttpConfig::max_chunks` 限制每个 HTTP/1 chunked 请求体的非零分块数（缓冲模式答 413，
流式模式触发 `BodyEvent::TooLarge`），`H2Config::reset_burst` 与 `H2Config::reset_rate` 提供令牌桶式
HTTP/2 流重置限速。`akit-listener::http_config` 已直接透传两者。

**问题。** fit 暴露了 `limits.max_chunks`（单个 HTTP/1 chunked 请求体允许的最大分块数，与解码后的字节数独立，
超出时缓冲请求体答 413、流式请求体按过大终止）以及 `limits.http2_stream_reset_burst` /
`limits.http2_stream_reset_rate`（基于令牌桶的 HTTP/2 流重置限速）。在 `akio` `v1.0.0`（`b773dac4`）中，
`HttpConfig` 尚无 `max_chunks` 字段，且 `H2Config` 仅提供固定时间窗的 `max_resets` + `reset_window`。

**证据。** 在 `akio` `v1.0.0` 中，`crates/akio-http/src/session.rs`（`HttpConfig`）只有 `max_header_bytes`
与 `max_body_bytes`，没有总分块数上限（v1.0.0 之后的 `8c77c09fb` 增加了硬编码 1024 的极小分块上限，但非可配置
总分块数）；`crates/akio-http/src/h2.rs`（`H2Config`）按 `reset_window` 固定窗口统计重置次数。

**建议的 API。**
- `HttpConfig::max_chunks: usize`（0 表示不限）：限制每个 HTTP/1 chunked 请求体的总分块数，缓冲模式答 413，
  流式模式触发 `BodyEvent::TooLarge`。
- `H2Config` 上提供令牌桶式流重置限速（突发容量 + 每秒补充速率），使 `http2_stream_reset_burst` 与
  `http2_stream_reset_rate` 与 fit 的令牌桶语义一致，无需通过 `reset_window` 近似。

**akit 将如何使用。** `akit-listener::http_config` 将 `Listener::max_chunks` 透传至 `HttpConfig::max_chunks`，
并直接映射 `http2_stream_reset_burst` / `http2_stream_reset_rate`。在此之前，`limits.max_chunks` 已完成校验
并在重载时触发监听器重建，HTTP/2 重置突发/速率暂通过 `H2Config::max_resets` 与 `reset_window` 近似映射。

## A335 公开 `Response::body_bytes()` 与 `Response::set_body()` 以支持共享静态响应体

**状态。** 已提出（2026-12-27），升级至 `akio` `v1.0.0` 后发现。**已完成**：已在 akio 主干落地并固定版本
（`901df953`，2026-12-27）：`Response::body_bytes(&self) -> &[u8]` 已公开，新增
`Response::set_body(&mut self, Vec<u8>)` 替换响应体并清空 `shared` 与 `file`。
`akit-middleware/src/compress.rs` 已直接压缩 `resp.body_bytes()` 并调用 `resp.set_body()`，移除了
`PassThrough` `BodyFilter` 兼容包装。

**问题。** 在 `akio-http` `v1.0.0` 中，`Files` 将内存缓存的静态文件放入 `pub(crate)` 字段
`Response::shared: Option<akio_buf::SharedBuf>`，而 `Response::body` 为空。外部响应过滤器（如
`akit-middleware` 的 `compress` 中间件）既无法调用 `pub(crate)` 的 `Response::body_bytes()`，也无法清除
`Response::shared`：仅覆盖 `resp.body` 会保留 `resp.shared`，导致 `akio-http` 把未压缩的 `shared` 字节与
`Content-Encoding` 一同发给客户端。

**证据。** `crates/akio-http/src/message.rs` 定义了 `pub(crate) shared: Option<SharedBuf>` 与
`pub(crate) fn body_bytes(&self) -> &[u8]`，`crates/akio-http/src/files.rs` 设置了
`r.shared = Some(bytes.clone())`。`akio-http` 自带的 `middleware::compress` 通过读取 `resp.body_bytes()`
并置 `resp.shared = None` 处理，而外部 crate 无法这样做。

**建议的 API。**
- 公开 `pub fn body_bytes(&self) -> &[u8]`（优先返回 `shared`，否则返回 `body`）。
- 新增 `pub fn set_body(&mut self, body: Vec<u8>)`（或 `pub fn take_body(&mut self) -> Vec<u8>`），在替换
  `self.body` 时同时清空 `self.shared = None`。

**akit 将如何使用。** `akit-middleware/src/compress.rs` 可直接压缩 `resp.body_bytes()` 并调用
`resp.set_body(compressed)`，从而移除当前为绕过 `shared` 限制而引入的 `PassThrough` `BodyFilter` 流式转换包装。
