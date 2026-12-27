# 配置参考

[English](config.md) | [简体中文](config.zh-CN.md)

<!-- BEGIN GENERATED 与 END GENERATED 之间的表格由 tools/config-reference.py 根据 fit 固定版本的 schema、
tests/compat/supported.txt（与 akit-config 的字段列表保持一致）和 tools/config-reference-notes.json 生成，
请勿手工修改；重新生成：python3 tools/config-reference.py。表格之外的说明和示例为手写，每个示例都由
crates/akit/tests/docs_examples.rs 以 akit validate 检查。 -->

akit 配置的每个字段：配置的每一部分是做什么的、一个示例，以及一张字段表，列出每个字段的类型、默认值和说明。akit
读取 fit 的配置（[决定 002](../decisions/002-config-compatibility.zh-CN.md)）：字段、默认值和含义都相同，格式也是同样的三种，
[.conf 文件](https://github.com/lesismal/fit/blob/main/docs/reference/fit.zh-CN.md)、YAML 或 JSON，都可以拆分到多个文件中。
以网关命名的九个默认值是 akit 的：fit 写 `fit` 的地方写 `akit`（[决定 037](../decisions/037-akit-names.zh-CN.md)）。
akit 与 fit 不同之处，在表格中以 **akit：** 标出。
<!-- END GENERATED -->

<!-- BEGIN GENERATED: summary -->
fit 的配置共有 3888 个字段（fit `6ddde2ca`，按[兼容性页面](../compatibility.zh-CN.md)的方式计数），akit 读取其中 **3838** 个，其余按名称拒绝为“尚不支持”（not supported yet），另有 **2** 个 akit 自己的字段。akit 读取的 552 个对象，下文各有一张表。
<!-- END GENERATED -->

字段说明来自 fit 代码中的 `doc` 标签，是英文的，所以每个字段的完整说明在[英文版](config.md)的同一张表中；本页的表格给出每个字段的
类型、默认值、是否支持，以及 akit 与 fit 的差别。表格的读法：

- 不写的字段取其默认值（若有）；标为“必填”的字段必须写。
- 时长是 `"1.5s"`、`"2m"` 这样的字符串；“字节数或百分比”是字节数，或 `"50%"` 这样的内存份额；在 `.conf` 文件中大小可以写成
  `64KiB`、`1GiB`。
- “对象”链接到该对象自己的表。
- **尚不支持**（not supported yet）：fit 读取而 akit 尚未读取的字段。akit 按名称拒绝它，报告
  `not supported yet: <路径>` 并且不启动；akit 从不读取一个字段后又忽略它。[兼容性页面](../compatibility.zh-CN.md)
  列出 fit 的每个字段以及 akit 是否读取，包括 akit 整体拒绝的部分中的字段。
- **akit 扩展**：fit 没有的字段（[见下文](#akit-的扩展)）。

本页每个示例都是完整的配置，由一个测试以 `akit validate` 检查。示例中的文件相对于 akit 运行时所在的目录：`public/`（要提供的目录）、
`certs/example.com.pem` 和 `certs/example.com.key`（证书及其私钥）、`certs/ca.pem`（CA）、`admin.token`（令牌）、`lists/deny.txt`（地址列表），以及
`plugins/headers.wasm` 和 `plugins/http_headers.wasm`（fit ABI 和 Proxy-Wasm 的 WebAssembly 插件）。`akit validate` 与 `akit run` 一样打开配置中指定的文件：证书无法加载、静态根目录不存在、
插件无法编译都是错误。

## 目录

- [配置](#配置)
- [监听器](#监听器)：[`listeners[]`](#cfg-listeners)、[`tls`](#cfg-listeners-tls)、[`tls.certificates[]`](#cfg-listeners-tls-certificates)、[`tls.client_auth`](#cfg-listeners-tls-client-auth)、[`socks`](#cfg-listeners-socks)、[`proxy_protocol`](#cfg-listeners-proxy-protocol)
- [路由](#路由)：[`routes[]`](#cfg-routes)、[`match`](#cfg-routes-match)、[`handler`](#cfg-routes-handler)、[`middleware[]`](#cfg-routes-middleware)
- [上游](#上游)：[`upstreams[]`](#cfg-upstreams)、[`sticky_cookie`](#cfg-upstreams-sticky-cookie)、[`health_check`](#cfg-upstreams-health-check)
- [服务](#服务)
- [访问控制列表](#访问控制列表)：[`access`](#cfg-access)、[`listeners[].access`](#cfg-listeners-access)、[`routes[].access`](#cfg-routes-access)、[`services[].access`](#cfg-services-access)、[`admin.access`](#cfg-admin-access)
- [访问日志](#访问日志)
- [日志](#日志)：[`log`](#cfg-log)、[`rotate`](#cfg-log-rotate)、[`loggers`](#cfg-log-loggers)、[`loggers.*.rotate`](#cfg-log-loggers-rotate)
- [遥测](#遥测)
- [上限](#上限)
- [引擎](#引擎)
- [Admin API](#admin-api)：[`admin`](#cfg-admin)、[`console`](#cfg-admin-console)、[`console.users[]`](#cfg-admin-console-users)、[`console.access`](#cfg-admin-console-access)
- [默认 HTTPS](#默认-https)
- [指标](#指标)
- [ACME](#acme)：[`acme`](#cfg-acme)、[`on_demand`](#cfg-acme-on-demand)、[`shared_storage`](#cfg-acme-shared-storage)
- [Provider](#provider)：[`docker`](#cfg-providers-docker)、[`consul`](#cfg-providers-consul)、[`consul_kv`](#cfg-providers-consul-kv)、[`etcd`](#cfg-providers-etcd)、[`kubernetes`](#cfg-providers-kubernetes)
- [隧道](#隧道)：[`tunnel.hub`](#cfg-tunnel-hub)、[`tunnel.node`](#cfg-tunnel-node)、[`tunnel.proxy`](#cfg-tunnel-proxy)
- [LLM](#llm)：[`llm.hub`](#cfg-llm-hub)、[`llm.node`](#cfg-llm-node)、[`llm.proxy`](#cfg-llm-proxy)
- [WebRTC](#webrtc)：[`webrtc.turn`](#cfg-webrtc-turn)、[`webrtc.media`](#cfg-webrtc-media)、[`webrtc.proxy`](#cfg-webrtc-proxy)
- [媒体鉴权](#媒体鉴权)：[`media_auth[]`](#cfg-media-auth)
- [流媒体](#流媒体)：[`streaming`](#cfg-streaming)、[`rtmp`](#cfg-streaming-rtmp)、[`rtsp`](#cfg-streaming-rtsp)、[`srt`](#cfg-streaming-srt)、[`webrtc`](#cfg-streaming-webrtc)
- [BitTorrent](#bittorrent)：[`bittorrent.client`](#cfg-bittorrent-client)、[`bittorrent.tracker`](#cfg-bittorrent-tracker)
- [同步](#同步)：[`sync.pipelines[]`](#cfg-sync-pipelines)、[`sinks[]`](#cfg-sync-pipelines-sinks)、[`dead_letter`](#cfg-sync-pipelines-dead-letter)
- [处理器](#处理器)：[`respond`](#respond)、[`static`](#static)、[`proxy`](#proxy)、[`bt_publish`](#bt_publish)、[`bt_tracker`](#bt_tracker)、[`fastcgi`](#fastcgi)、[`forward_proxy`](#forward_proxy)、[`whip`](#whip)、[`whep`](#whep)、[`webrtc_proxy`](#webrtc_proxy)、[`httpflv`](#httpflv)、[`hls`](#hls)、[`stream_whip`](#stream_whip)、[`stream_whep`](#stream_whep)、[`media_pages`](#media_pages)
- [中间件](#中间件)：[`basic_auth`](#basic_auth)、[`body_limit`](#body_limit)、[`cache`](#cache)、[`circuit_breaker`](#circuit_breaker)、[`client_cert`](#client_cert)、[`compress`](#compress)、[`concurrency_limit`](#concurrency_limit)、[`forward_auth`](#forward_auth)、[`headers`](#headers)、[`jwt`](#jwt)、[`rate_limit`](#rate_limit)、[`redirect`](#redirect)、[`rewrite`](#rewrite)、[`wasm`](#wasm)
- [akit 的扩展](#akit-的扩展)
- [akit 尚不读取的部分](#akit-尚不读取的部分)

## 配置

配置是一个对象，其中没有必填的部分：只有一条路由、且其 match 指定了主机名的配置，会以 HTTPS 提供服务，并为该主机申请证书
（[默认 HTTPS](#默认-https)）。名称精确匹配；未知字段、类型错误的值和重复的键都是错误，每个都报告其文件、行和列，akit 不会启动
（重载时则保留正在运行的配置）。

```fit
listener web :8080 http/1.1 h2c

route hello {
	match { path /hello }
	handler respond { body "hello from akit\n" }
}
```

同一配置的 YAML 写法：

```yaml
listeners:
  - name: web
    address: :8080
    protocols: [http/1.1, h2c]
routes:
  - name: hello
    match:
      path: [/hello]
    handler:
      module: respond
      params:
        body: "hello from akit\n"
```

以及 JSON 写法，即 Admin API 读写的形式：

```json
{
  "listeners": [{"name": "web", "address": ":8080", "protocols": ["http/1.1", "h2c"]}],
  "routes": [
    {"name": "hello", "match": {"path": ["/hello"]},
     "handler": {"module": "respond", "params": {"body": "hello from akit\n"}}}
  ]
}
```

`akit adapt` 与 `fit adapt` 一样在三者之间转换，`akit fmt` 把配置的各文件按各自的格式重新写出。`.conf` 文件的 `import` 和
`include` 尚不支持：在命令行上给出每个文件（`-c` 可以重复给出，也可以指定目录）。

### `config`

<!-- BEGIN GENERATED: config -->
<a id="cfg-config"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-config)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `access` | [对象](#cfg-access) |  |  |
| `access_log` | [对象](#cfg-access-log) |  |  |
| `acme` | [对象](#cfg-acme) |  |  |
| `admin` | [对象](#cfg-admin) |  |  |
| `auto_https` | [对象](#cfg-auto-https) |  |  |
| `bittorrent` | [对象](#cfg-bittorrent) |  |  |
| `cache` | [对象](#cfg-cache) |  |  |
| `certificates` | [对象](#cfg-certificates)的列表 |  |  |
| `disabled` | 字符串的列表 |  |  |
| `engine` | [对象](#cfg-engine) |  |  |
| `hosts` | [对象](#cfg-hosts)的列表 |  |  |
| `limits` | [对象](#cfg-limits) |  |  |
| `listeners` | [对象](#cfg-listeners)的列表 |  |  |
| `llm` | [对象](#cfg-llm) |  | **akit：**像 fit 一样读取并检查（I98）。在 LLM 的迭代运行这些角色之前（I104–I109），`akit run` 拒绝设置了角色的配置。 |
| `log` | [对象](#cfg-log) |  |  |
| `media_auth` | [对象](#cfg-media-auth)的列表 |  | **akit：**由 `akit run` 应用（I121），每个策略在重载时就地修改。token 的 cookie 为 `akit_media_token`，401 的质询为 `Bearer realm="akit"`（决定 037）；akit 签发的 token 采用 fit 的格式，fit 和 akit 都接受（决定 040）。 |
| `media_library` | [对象](#cfg-media-library)的列表 |  |  |
| `metrics` | 对象 |  |  |
| `pprof` | 对象 |  | **尚不支持**（not supported yet）：按名称拒绝。 |
| `providers` | [对象](#cfg-providers)的列表 |  |  |
| `routes` | [对象](#cfg-routes)的列表 |  |  |
| `schema_version` | 整数，1 到 1 | `1` |  |
| `services` | [对象](#cfg-services)的列表 |  |  |
| `streaming` | [对象](#cfg-streaming) |  | **akit：**由 `akit run` 基于 akio-media 的 hub 运行（I122、I124），其监听器在监听器的引擎上，其 `webrtc` 端口是承载 akio-media 的 WHIP 和 WHEP 会话的 ICE lite akio-webrtc 服务器。指标为 `akit_streaming_*`。 |
| `sync` | [对象](#cfg-sync) |  |  |
| `telemetry` | [对象](#cfg-telemetry) |  |  |
| `tunnel` | [对象](#cfg-tunnel) |  | **akit：**像 fit 一样读取并检查（I98）；`akit run` 在监听器的引擎上运行这三个角色（I101），其链路与 fit 的协议逐字节相同，使 akit 的 hub、node 和 proxy 能与 fit 的互连（决定 038）。链路走 `tcp`、`tls`（I102）、`quic`（I102b），以及 `ws` 和 `wss`（I102c，基于 akio-ws）。hub 的 `console_socket` 和 proxy 的 `web_proxies` 使用 fit 的密封 WebSocket（I103b）。 |
| `upstreams` | [对象](#cfg-upstreams)的列表 |  |  |
| `webrtc` | [对象](#cfg-webrtc) |  | **akit：**像 fit 一样读取并检查（I110，决定 039）；`akit run` 在监听器的引擎上运行 `turn`（I111、I112）、`media`（I113）和 `proxy`（I114）。 |
<!-- END GENERATED -->

## 监听器

监听器是一个地址以及在该地址上提供的协议。路由和服务按 `name` 引用监听器；不指定监听器的路由服务于所有监听器。

- **协议。** 无 TLS 时为 `http/1.1` 和 `h2c`（明文 HTTP/2）；有 `tls` 时为 `h2`（经 ALPN 选择的 HTTP/2）和 `h3`（基于 QUIC 的
  HTTP/3，使用同一端口的 UDP，并以 `Alt-Svc` 告知客户端）。`tcp` 把原始连接代理给[服务](#服务)，`udp` 代理数据报，`socks` 是
  SOCKS5 和 SOCKS4 正向代理。不写协议的监听器提供 `http/1.1`，有 TLS 时提供 `http/1.1` 和 `h2`。多个协议可以共用一个端口：
  akit 按客户端最先发送的内容区分它们。
- **TLS。** `tls` 使监听器的 HTTP 成为 HTTPS，证书可以来自文件、来自 [ACME](#acme) 为列出的名称申请，或在握手时申请
  （`on_demand`）。空的 `tls`（`{}`）为该监听器所服务路由的主机名获取证书。`client_auth` 要求客户端出示证书（双向 TLS）。证书
  文件变化时会重新加载（`akit run -watch-certs`，默认开启），不会关闭监听器。
- **在代理之后。** `proxy_protocol` 接受其信任的代理发来的 PROXY 协议头，并把每个连接当作来自该头指明的客户端。
- **在内核中。** akit 自己的 `sockmap` 在能加载 akio 的 eBPF 中继时，于内核中拼接 `tcp` 监听器被代理的连接。

重载时，地址、协议和 TLS 设置都未改变的监听器连同其连接一起保留；改变了的监听器重新绑定，旧的排空。

```fit
listener web :8080 http/1.1 h2c

listener secure :8443 http/1.1 h2 h3 {
	tls certs/example.com.pem certs/example.com.key
}

listener internal 127.0.0.1:8081 { proxy_protocol { trusted 10.0.0.0/8 } }

route { listeners secure; handler respond { body secure } }
route { listeners web internal; handler respond { body plain } }
```

### `listeners[]`

<!-- BEGIN GENERATED: listeners[] -->
<a id="cfg-listeners"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-listeners)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | 必填 |  |
| `name` | 字符串 | 必填 |  |
| `access` | [对象](#cfg-listeners-access) |  |  |
| `disabled` | 布尔值 |  |  |
| `mptcp` | 布尔值 |  | **尚不支持**（not supported yet）：按名称拒绝。 |
| `protocols` | 字符串：`http/1.1`、`h2c`、`h2`、`h3`、`tcp`、`udp`、`socks`的列表 |  | **akit：**有 `h2c` 而没有 `http/1.1` 时，监听器只以先验知识提供 HTTP/2，与 fit 相同（I79b）：发送其他内容的客户端会先收到 akio 的 `GOAWAY`（`PROTOCOL_ERROR`）再被关闭连接，而 fit 不发送任何内容直接关闭（akio 的 ADR-174）。 |
| `proxy_protocol` | [对象](#cfg-listeners-proxy-protocol) |  |  |
| `sockmap` | 布尔值 | `false` | **akit 扩展**（[决定 010](../decisions/010-sockmap-relay.zh-CN.md)）。该监听器接受的 `tcp` 服务连接，在能加载 akio 的 eBPF sockmap 中继时（Linux 6.15 及以上，具备 `CAP_BPF` 和 `CAP_NET_ADMIN`）在内核中直接拼接，否则在用户态转发。只用于协议包含 `tcp` 的监听器。重载改变它时，只影响此后接受的连接。fit 把它当作未知字段拒绝。 |
| `socks` | [对象](#cfg-listeners-socks) |  |  |
| `tls` | [对象](#cfg-listeners-tls) |  |  |
<!-- END GENERATED -->

### `listeners[].tls`

<!-- BEGIN GENERATED: listeners[].tls -->
<a id="cfg-listeners-tls"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-listeners-tls)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `acme` | 字符串的列表 |  |  |
| `certificates` | [对象](#cfg-listeners-tls-certificates)的列表 |  |  |
| `client_auth` | [对象](#cfg-listeners-tls-client-auth) |  |  |
| `kernel_tls_offload` | 布尔值 |  | **akit：**随 `engine` 的设置一起支持。 |
| `max_version` | 字符串：`1.2`、`1.3` |  |  |
| `on_demand` | 布尔值 |  |  |
<!-- END GENERATED -->

### `listeners[].tls.certificates[]`

<!-- BEGIN GENERATED: listeners[].tls.certificates[] -->
<a id="cfg-listeners-tls-certificates"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-listeners-tls-certificates)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `cert_file` | 字符串 | 必填 |  |
| `key_file` | 字符串 | 必填 |  |
| `disabled` | 布尔值 |  |  |
<!-- END GENERATED -->

### `certificates[]`

<!-- BEGIN GENERATED: certificates[] -->
<a id="cfg-certificates"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-certificates)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `cert_file` | 字符串 | 必填 |  |
| `key_file` | 字符串 | 必填 |  |
| `disabled` | 布尔值 |  |  |
<!-- END GENERATED -->

### `hosts[]`

<!-- BEGIN GENERATED: hosts[] -->
<a id="cfg-hosts"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-hosts)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `name` | 字符串 | 必填 |  |
| `listeners` | 字符串的列表 |  |  |
| `note` | 字符串 |  |  |
<!-- END GENERATED -->

### `listeners[].tls.client_auth`

<!-- BEGIN GENERATED: listeners[].tls.client_auth -->
<a id="cfg-listeners-tls-client-auth"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-listeners-tls-client-auth)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `ca_files` | 字符串的列表 | 必填 |  |
| `mode` | 字符串：`require`、`verify_if_given` | `"require"` |  |
<!-- END GENERATED -->

### `listeners[].socks`

与 [`forward_proxy`](#forward_proxy) 处理器的参数是同一个对象。

```fit
listener egress 127.0.0.1:1080 socks {
	socks { clients 127.0.0.1/32; allow *.example.com; ports 443 }
}
```

<!-- BEGIN GENERATED: listeners[].socks -->
<a id="cfg-listeners-socks"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-listeners-socks)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `clients` | 字符串的列表 | 必填 |  |
| `allow` | 字符串的列表 |  |  |
| `connect_timeout` | 时长 | `"10s"` |  |
| `deny` | 字符串的列表 |  |  |
| `idle_timeout` | 时长 | `"5m"` |  |
| `ports` | 整数的列表 |  |  |
<!-- END GENERATED -->

### `listeners[].proxy_protocol`

<!-- BEGIN GENERATED: listeners[].proxy_protocol -->
<a id="cfg-listeners-proxy-protocol"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-listeners-proxy-protocol)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `trusted` | 字符串的列表 | 必填 |  |
<!-- END GENERATED -->

## 路由

路由说明它接受哪些请求（`match`）、请求按顺序经过的[中间件](#中间件)，以及应答的[处理器](#处理器)。每个请求只交给一条路由：

1. 请求所到监听器上、其 `match` 与请求匹配的路由：`match` 的每个字段都必须满足，同一字段内满足所列值之一即可；
2. 其中 `priority` 最高的；
3. 优先级相同时，主机最具体的（精确，然后 `*.`，然后 `**.`，然后不限主机），然后路径最具体的（精确，然后最长前缀），然后设置
   其他匹配条件最多的，然后最先写的。

没有路由接受的请求答 404。不写的 `match` 字段匹配一切；`path` 接受精确路径和以 `*` 结尾的前缀；`path_regexp` 接受 Go 语法的
正则表达式（与 fit 相同，由 akit 转换）；`expr` 用 `&&`、`||`、`!` 和括号组合匹配条件，如
`Host("a.example") && (PathPrefix("/api/") || Method("POST"))`。路由在加载配置时编译成匹配器，而不是在每个请求时逐条查找。

任何路由看到路径之前，路径先被规范化，路由的中间件和处理器拿到的是同一路径：去掉点段（`/a/./b/../c` 即 `/a/c`），重复的斜杠
合为一个；`..` 越过 `/` 的路径，以及解码后的 `%2F` 或 `%5C` 构成空段或点段的路径，答 400。

在 `.conf` 文件中，`site` 把同一组主机名的路由写在一起：其中每个 `route` 取 site 的主机和自己的路径，site 的中间件在路由自己的
中间件之前。

```fit
upstream api {
	addresses 127.0.0.1:9000
}

site example.com {
	route /api/* {
		name api-writes
		match { method POST PUT DELETE }
		middleware basic_auth {
			users {
				username admin
				password_hash $2a$14$Zkx19XLiW6VYouLHR5NmfOFU0z2GTNmpkT/5qqR7hx4IjWJPDhjvG
			}
		}
		handler proxy { upstream api }
	}
	route /api/* {
		name api
		handler proxy { upstream api }
	}
	route {
		name home
		handler respond { body home }
	}
}
```

### `routes[]`

<!-- BEGIN GENERATED: routes[] -->
<a id="cfg-routes"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `handler` | [对象](#cfg-routes-handler) | 必填 |  |
| `access` | [对象](#cfg-routes-access) |  |  |
| `listeners` | 字符串的列表 |  |  |
| `match` | [对象](#cfg-routes-match) |  |  |
| `middleware` | [对象](#cfg-routes-middleware)的列表 |  |  |
| `name` | 字符串 |  |  |
| `priority` | 整数 |  |  |
<!-- END GENERATED -->

### `routes[].match`

<!-- BEGIN GENERATED: routes[].match -->
<a id="cfg-routes-match"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-match)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `expr` | 字符串 |  |  |
| `header` | 值为字符串的列表的映射 |  |  |
| `host` | 字符串的列表 |  |  |
| `method` | 字符串的列表 |  |  |
| `path` | 字符串的列表 |  |  |
| `path_regexp` | 字符串的列表 |  |  |
| `query` | 值为字符串的列表的映射 |  |  |
| `remote_ip` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `routes[].handler`

一个模块：`module` 指定模块，`params` 是该模块自己的参数，见[处理器](#处理器)一章。

<!-- BEGIN GENERATED: routes[].handler -->
<a id="cfg-routes-handler"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`bt_publish`、`bt_stream`、`bt_tracker`、`fastcgi`、`forward_proxy`、`hls`、`httpflv`、`media_pages`、`media_tokens`、`proxy`、`respond`、`static`、`stream_whep`、`stream_whip`、`sync_ingest`、`vod`、`webdav`、`webrtc_proxy`、`websockify`、`whep`、`whip` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `routes[].middleware[]`

一个模块：`module` 指定模块，`params` 是该模块自己的参数，见[中间件](#中间件)一章。

<!-- BEGIN GENERATED: routes[].middleware[] -->
<a id="cfg-routes-middleware"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-middleware)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`basic_auth`、`body_limit`、`cache`、`circuit_breaker`、`client_cert`、`compress`、`concurrency_limit`、`forward_auth`、`headers`、`jwt`、`rate_limit`、`redirect`、`rewrite`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

## 上游

上游是一组有名字的服务器，[proxy](#proxy) 处理器、[`forward_auth`](#forward_auth) 和[服务](#服务)把请求发给它。

- **负载均衡**（`load_balancing`）：`round_robin` 轮流；`weighted_round_robin` 按 `weights` 轮流；`least_conn` 发给进行中请求
  最少的地址；`random` 随机；`p2c` 随机选两个取较空闲者；`ip_hash`、`uri_hash`、`header_hash` 和 `cookie_hash` 对相同的客户端
  地址、URI、头部或 cookie 选相同的地址（后两者由 `hash_key` 指定）。`sticky_cookie` 用 akit 的 cookie 让每个客户端固定在一个
  地址上。
- **连接**：每个地址至多 `max_conns` 个连接，超出后至多 `max_pending` 个请求排队，至多 `max_idle_conns` 个空闲连接保留
  `idle_timeout`。
- **超时**：`connect_timeout`、`response_header_timeout`（到响应开始）、`response_idle_timeout`（响应体中的静默）和
  `response_timeout`（整个响应）。
- **健康**：被动地，在 `fail_timeout` 内失败 `max_fails` 次的地址被摘除 `fail_timeout`；主动地，`health_check` 以 HTTP 或 TCP
  探测每个地址。
- **协议**：`http/1.1`、`h2c`，或基于 TLS 的 `h2`，可设 `tls_server_name`、`tls_ca_file` 和客户端证书（`tls_cert_file`、
  `tls_key_file`）。

请求经 akio 的异步 HTTP 客户端发往上游：没有 I/O 线程会等待上游。

```fit
listener web :8080

upstream app 10.0.0.1:8080 10.0.0.2:8080 {
	load_balancing least_conn
	connect_timeout 3s
	max_fails 3
	fail_timeout 30s
	health_check { path /healthz; interval 5s }
}

route { handler proxy { upstream app } }
```

### `upstreams[]`

<!-- BEGIN GENERATED: upstreams[] -->
<a id="cfg-upstreams"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-upstreams)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `addresses` | 字符串的列表 | 必填 |  |
| `name` | 字符串 | 必填 |  |
| `connect_timeout` | 时长 | `"10s"` |  |
| `deny_internal` | 布尔值 |  | **akit：**随 Kubernetes provider 的 ExternalName Service（`allow_external_name_services`）一起支持。 |
| `fail_timeout` | 时长 | `"10s"` |  |
| `hash_key` | 字符串 |  |  |
| `health_check` | [对象](#cfg-upstreams-health-check) |  |  |
| `idle_timeout` | 时长 | `"60s"` |  |
| `load_balancing` | 字符串：`round_robin`、`weighted_round_robin`、`least_conn`、`random`、`p2c`、`ip_hash`、`uri_hash`、`header_hash`、`cookie_hash` |  |  |
| `max_conns` | 整数，≥ 0 | `10000` |  |
| `max_fails` | 整数，≥ 0 | `1` |  |
| `max_idle_conns` | 整数，≥ 0 | `32` |  |
| `max_pending` | 整数，≥ 0 | `50000` |  |
| `protocol` | 字符串：`http/1.1`、`h2c`、`h2` | `"http/1.1"` |  |
| `response_header_timeout` | 时长 | `"60s"` |  |
| `response_idle_timeout` | 时长 | `"60s"` |  |
| `response_timeout` | 时长 | `"1h"` |  |
| `sticky_cookie` | [对象](#cfg-upstreams-sticky-cookie) |  |  |
| `tls_ca_file` | 字符串 |  |  |
| `tls_cert_file` | 字符串 |  |  |
| `tls_key_file` | 字符串 |  |  |
| `tls_server_name` | 字符串 |  |  |
| `weights` | 整数，1 到 1000的列表 |  |  |
<!-- END GENERATED -->

### `upstreams[].sticky_cookie`

<!-- BEGIN GENERATED: upstreams[].sticky_cookie -->
<a id="cfg-upstreams-sticky-cookie"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-upstreams-sticky-cookie)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `max_age` | 时长 |  |  |
| `name` | 字符串 | `"akit_sticky"` | **akit：**fit 的默认值是 `fit_sticky`，已改名（决定 037）。 |
| `path` | 字符串 | `"/"` |  |
| `secure` | 布尔值 |  |  |
<!-- END GENERATED -->

### `upstreams[].health_check`

<!-- BEGIN GENERATED: upstreams[].health_check -->
<a id="cfg-upstreams-health-check"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-upstreams-health-check)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `expect_status` | 整数，100 到 599的列表 |  |  |
| `fails` | 整数，≥ 0 | `2` |  |
| `host` | 字符串 |  |  |
| `interval` | 时长 | `"5s"` |  |
| `jitter` | 时长 |  |  |
| `passes` | 整数，≥ 0 | `2` |  |
| `path` | 字符串 | `"/"` |  |
| `port` | 整数，1 到 65535 |  |  |
| `timeout` | 时长 | `"2s"` |  |
| `type` | 字符串：`http`、`tcp` | `"http"` |  |
<!-- END GENERATED -->

## 服务

服务在四层代理：`tcp` 监听器的连接逐字节转发，`udp` 监听器的数据报按客户端建立会话，发给上游的地址，按上游的负载均衡和
健康状况选择。TLS 连接可以按其请求的名称（`server_names`）区分，并且不终止 TLS 直接透传；`proxy_protocol` 告诉上游客户端是谁。
背压双向联动：一侧不读，另一侧的读取就暂停。

```fit
listener postgres :5432 tcp
listener dns :53 udp
listener tls :8443 tcp

upstream db 10.0.0.5:5432
upstream resolvers 10.0.0.53:53 10.0.0.54:53
upstream mail 10.0.0.25:8443

service postgres { listeners postgres; upstream db; idle_timeout 30m }
service dns { listeners dns; upstream resolvers }
service mail { listeners tls; upstream mail; server_names mail.example.com }
```

### `services[]`

<!-- BEGIN GENERATED: services[] -->
<a id="cfg-services"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-services)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `listeners` | 字符串的列表 | 必填 |  |
| `name` | 字符串 | 必填 |  |
| `upstream` | 字符串 | 必填 |  |
| `access` | [对象](#cfg-services-access) |  |  |
| `idle_timeout` | 时长 |  |  |
| `max_conns` | 整数，≥ 0 | `10000` |  |
| `proxy_protocol` | 字符串：`v1`、`v2` |  |  |
| `server_names` | 字符串的列表 |  |  |
<!-- END GENERATED -->

## 访问控制列表

akit 为哪些客户端地址提供服务，由 IP 地址和 CIDR 前缀的允许列表（白名单）和拒绝列表（黑名单）决定，可以写在配置中，
也可以写在文件中，就像为防火墙发布的那些列表一样。顶层的 `access` 是全局的：每个监听器、路由、服务以及 Admin API 都遵循它。它们各自也可以设置
自己的 `access`，它先作决定，因此更具体的设置优先：

- 列表的 `deny` 拒绝一个地址，无论它的 `allow` 包含什么；
- 否则它的 `allow` 为其中包含的地址提供服务；
- 否则，当它的 `allow` 有条目时，拒绝该地址，因为允许列表只为其中的地址提供服务；
- 否则它不表态，由外面的下一个决定：路由的，然后是其监听器的，最后是全局的；服务的，然后是其监听器的，最后是全局的；
  Admin API 的，然后是全局的。没有任何列表表态的地址会被服务。

因此路由的 `allow` 可以为全局 `deny` 拒绝的地址提供服务，路由的 `deny` 也可以拒绝全局 `allow` 放行的地址；
`allow 0.0.0.0/0 ::/0` 让一个路由或服务向所有地址开放，无论全局访问列表怎么说。

能在接受连接时决定的，akit 就在那时决定：被拒绝的 TCP 连接在读取任何内容之前就被 akio 的 accept 过滤器关闭。
只有一个不带 `server_names` 的服务、独占端口的 `tcp` 监听器也是如此，按该服务的访问列表决定。
监听器的路由或服务设置了自己的访问列表、或监听器接受 PROXY 头时，改为之后再决定：被拒绝的 HTTP 请求回答 `403`，
被拒绝的 `tcp` 连接在知道其服务后关闭（在按监听器需要读完它的 PROXY 头和 ClientHello 之后），监听器 `socks` 的客户端
在发出请求时被拒绝。地址是连接的地址，或其 PROXY 头指明的地址，从不使用 `X-Forwarded-For` 的。变更只影响此后开始的连接：
重载修改列表而不重新绑定监听器，已经打开的连接、以及监听器在 accept 时已决定过的 HTTP/2 连接上之后的请求，不会再次检查。

Admin API（`admin.access`，也用于它提供的仪表盘）在自己的列表之后同样遵循全局访问列表，在 accept 时决定。与 `admin` 的其余部分不同，
它随每次应用的配置生效，无需重启。因此不包含 `127.0.0.1` 的全局 `allow` 也会把本地客户端挡在 Admin API 之外；要无论全局访问列表如何
都保留本地访问，就设置 API 自己的 `allow 127.0.0.1 ::1`，它先作决定。Unix 套接字上的 Admin API 从不检查：其对端没有地址，
此时设置 `admin.access` 是错误。应用的配置中的允许列表不包含发出该修改的地址时，不会关闭那个连接，但下一个连接会被拒绝。

列表文件每行一个条目，每行按内容区分，因此一个文件可以混用多种格式：一个地址或前缀，`#` 或 `;` 之后的内容被忽略；
一个区间，`first-last`；一行 eMule `ipfilter.dat`，`first - last , level , name`，级别高于 127 的行不计入（qBittorrent 的
读法，也是 eMule 默认过滤级别下的读法）；或一行 PeerGuardian `.p2p`，`name:first-last`。区间中的 IPv4 地址可以带前导零，
如 `ipfilter.dat` 的写法。空行以及以 `#`、`;` 或 `//` 开头的行被忽略；其他任何行都是错误，错误中写明文件和行号，配置不会被应用。
文件在应用配置时读取，文件变化时配置会像证书文件那样被重新应用（`akit run -watch-certs`）；每个文件最多 64 MiB。

在使用 ACME 的 HTTP-01 或 TLS-ALPN-01 质询获取证书的监听器上，允许列表必须放行 CA 的验证服务器，否则无法获得证书。

```fit
access { deny 203.0.113.0/24; deny_files lists/deny.txt }

listener web :8080
listener internal :8081 { access { allow 10.0.0.0/8 192.168.0.0/16 } }

route partners {
	listeners web
	match { path /partner/* }
	access { allow 203.0.113.7 198.51.100.0/24 }
	handler respond { body partners }
}

route { handler respond { body hello } }

listener postgres :5432 tcp
upstream db 10.0.0.5:5432
service postgres { listeners postgres; upstream db; access { allow 10.0.0.0/8 } }

admin { address 127.0.0.1:2019; access { allow 127.0.0.1 ::1 } }
```

### `access`

<!-- BEGIN GENERATED: access -->
<a id="cfg-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `listeners[].access`

<!-- BEGIN GENERATED: listeners[].access -->
<a id="cfg-listeners-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-listeners-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `admin.access`

<!-- BEGIN GENERATED: admin.access -->
<a id="cfg-admin-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-admin-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `services[].access`

<!-- BEGIN GENERATED: services[].access -->
<a id="cfg-services-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-services-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `routes[].access`

<!-- BEGIN GENERATED: routes[].access -->
<a id="cfg-routes-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

## 访问日志

每个请求一行，写到标准输出、标准错误或文件，经过有界的缓冲：输出跟不上时，超出缓冲的行被丢弃并计数，而不是拖住请求。文件
由 akit 自己的线程写入，从不由 I/O 线程写。`format` 决定行的写法：`json`（默认，每行一个对象）、`text`（每部分写成
`key=value`，即 logfmt）或 `line`（时间和级别，然后字段写成 `key=value`）。请求的级别取决于响应的状态码：400 以下为 info，4xx
为 warn，5xx 为 error；`level` 只写该级别及以上的请求。

文件输出经由它自己的写入端（决策 033）写入；akit 自身的日志与它写同一路径时共用这一个写入端：1 MiB 的队列和一个负责写入的线程，
磁盘慢时丢弃并计数日志行，而不拖住任何东西。`rotate` 在一次写入会使文件超过 `max_bytes` 之前轮转文件，也在 `interval` 的下一个
周期里的第一次写入时轮转，周期从 `time_zone` 时区的午夜算起（所以默认 `24h` 在本地午夜轮转，`1h` 在整点），以先到者为准。轮转
出的文件名为 `<output>.<yyyy-mm-ddThh-mm-ss.mmm>`，即轮转时刻的 UTC 时间，名字被占用时加 `-1`、`-2`，压缩后加 `.gz`。文件打开
时、每次轮转后以及每十分钟，依次删除早于 `max_age` 的轮转文件、超过 `max_files` 的、再从最旧的删起直到总量不超过
`max_total_bytes`；只删除轮转从该路径生成的文件名，绝不删除正在写的文件。`"rotate": {}` 即采用 fit 默认值的有界策略；没有
`rotate` 时文件无限增长，`akit run` 启动时会提示。重载时 `time_zone` 和 `rotate` 的每个字段就地生效；`output` 和 `format` 需
要重启。

```fit
listener web :8080

access_log {
	output stdout
	flush_interval 1s
	level warn
	format line
	time_zone UTC
}

route { handler respond { body hello } }
```

每天本地午夜或到 100 MiB 时轮转、保留两周且总量至多 2 GiB 的文件：

```fit
listener web :8080

access_log {
	output /var/log/akit/access.log
	rotate {
		interval 24h
		max_bytes 100MiB
		max_age 336h
		max_total_bytes 2GiB
	}
}

route { handler respond { body hello } }
```

### `access_log`

<!-- BEGIN GENERATED: access_log -->
<a id="cfg-access-log"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-access-log)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `buffer_bytes` | 整数，≥ 0 | `4194304` |  |
| `flush_interval` | 时长 | `"1s"` |  |
| `format` | 字符串：`json`、`text`、`line` | `"json"` |  |
| `level` | 字符串：`info`、`warn`、`error` | `"info"` |  |
| `output` | 字符串 | `"stdout"` |  |
| `rotate` | [对象](#cfg-access-log-rotate) |  |  |
| `time_zone` | 字符串 |  |  |
<!-- END GENERATED -->

### `access_log.rotate`

<!-- BEGIN GENERATED: access_log.rotate -->
<a id="cfg-access-log-rotate"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-access-log-rotate)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `compress` | 布尔值 | `true` |  |
| `interval` | 时长 |  |  |
| `max_age` | 时长 | `"720h"` |  |
| `max_bytes` | 整数，≥ 0 | `1073741824` |  |
| `max_files` | 整数，≥ 0 |  |  |
| `max_total_bytes` | 整数，≥ 0 | `1073741824` |  |
<!-- END GENERATED -->

## 日志

akit 自身的日志：akit 关于自身的消息（证书、provider、遥测、FastCGI 应用的标准错误、它的文件、akio 的引擎），区别于访问日志为每个
请求写的一行。每条消息来自 fit 的某个日志器：`server`、`admin`、`tls`、`provider`、`telemetry`、`access_log`、`plugin`、
`fastcgi` 和 `engine`（akio 的警告和错误；它的 info 和 debug 记录算作引擎的 debug，正如 fib 的引擎行默认不输出）；fit 的
`llm`、`tunnel`、`webrtc`、`sync` 和 `bittorrent` 也接受，留给带来它们的路线。低于日志器级别的消息不做格式化。行的写法与 fit（fib）
相同：`line` 依次写时间、级别和消息，再写 `logger=` 及其他属性；`text`（logfmt）和 `json` 与 Go 的 log/slog 写法相同；每种格式都
按 `time_zone` 写时间，默认本地时区。未设置 `output` 时，debug 和 info 写标准输出，warn 和 error 写标准错误；文件经由与访问日志相同
的写入端写入（决策 033），两者写同一路径时共用，此时只能有一个 `rotate` 和一个 `time_zone`。在 `akit run` 读完配置之前，以及在
`akit validate` 中，消息以 `akit: <消息>` 写到标准错误。akit 命令本身的输出行（`akit: listener …`、`akit: reloaded …`）原样打印，
不经过日志。

```fit
listener web :8080

log {
	level info
	levels { tls debug }
	format json
	time_zone utc
	loggers {
		engine { output /var/log/akit/engine.log; format line; rotate { interval 24h } }
	}
}

route { handler respond { body hello } }
```

### `log`

<!-- BEGIN GENERATED: log -->
<a id="cfg-log"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-log)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `format` | 字符串：`line`、`text`、`json` | `"line"` | **akit：**格式与 fit 相同，即 fib 的写法（不使用 akio 自己的日志格式）：`line` 同 fib，`text` 和 `json` 同 Go 的 log/slog。 |
| `level` | 字符串：`debug`、`info`、`warn`、`error` | `"info"` |  |
| `levels` | 值为字符串的映射 |  | **akit：**`engine` 接收 akio 的记录：警告和错误保持其级别，info 和 debug 记录按 debug 写（fib 的引擎行默认不输出）。消息不带级别的 akit crate（ACME、OCSP、provider、遥测、FastCGI 的 stderr）按 warn 写。`plugin` 暂无消息。 |
| `loggers` | 值为[对象](#cfg-log-loggers)的映射 |  |  |
| `output` | 字符串 |  |  |
| `rotate` | [对象](#cfg-log-rotate) |  |  |
| `time_zone` | 字符串 |  | **akit：**IANA 名称从系统的 zoneinfo 文件读取，与 `access_log.time_zone` 相同；fit 内嵌了 Go 的时区数据库。 |
<!-- END GENERATED -->

### `log.rotate`

<!-- BEGIN GENERATED: log.rotate -->
<a id="cfg-log-rotate"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-log-rotate)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `compress` | 布尔值 | `true` |  |
| `interval` | 时长 |  |  |
| `max_age` | 时长 | `"720h"` |  |
| `max_bytes` | 整数，≥ 0 | `1073741824` |  |
| `max_files` | 整数，≥ 0 |  |  |
| `max_total_bytes` | 整数，≥ 0 | `1073741824` |  |
<!-- END GENERATED -->

### `log.loggers`

某个日志器自己的设置，按名字给出；它未写的部分取日志的设置。

<!-- BEGIN GENERATED: log.loggers.* -->
<a id="cfg-log-loggers"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-log-loggers)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `format` | 字符串：`line`、`text`、`json` |  |  |
| `level` | 字符串：`debug`、`info`、`warn`、`error` |  |  |
| `output` | 字符串 |  |  |
| `rotate` | [对象](#cfg-log-loggers-rotate) |  |  |
<!-- END GENERATED -->

### `log.loggers.*.rotate`

<!-- BEGIN GENERATED: log.loggers.*.rotate -->
<a id="cfg-log-loggers-rotate"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-log-loggers-rotate)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `compress` | 布尔值 | `true` |  |
| `interval` | 时长 |  |  |
| `max_age` | 时长 | `"720h"` |  |
| `max_bytes` | 整数，≥ 0 | `1073741824` |  |
| `max_files` | 整数，≥ 0 |  |  |
| `max_total_bytes` | 整数，≥ 0 | `1073741824` |  |
<!-- END GENERATED -->

## 遥测

基于 OTLP/HTTP 的 OpenTelemetry：每个被采样的请求一个 span，W3C trace context 继续传给上游，akit 的指标定期导出，都发给
collector。在 akit 启动时读取。

```fit
listener web :8080
route { handler respond }

telemetry {
	endpoint http://otel-collector:4318
	service_name edge
	traces { sample_ratio 0.1 }
	metrics { interval 30s }
}
```

### `telemetry`

<!-- BEGIN GENERATED: telemetry -->
<a id="cfg-telemetry"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-telemetry)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `endpoint` | 字符串 | `"http://127.0.0.1:4318"` |  |
| `headers_file` | 字符串 |  |  |
| `key_file` | 字符串 |  |  |
| `metrics` | [对象](#cfg-telemetry-metrics) |  |  |
| `service_name` | 字符串 | `"akit"` | **akit：**fit 的默认值是 `fit`，已改名（决定 037）。 |
| `timeout` | 时长 | `"10s"` |  |
| `traces` | [对象](#cfg-telemetry-traces) |  |  |
<!-- END GENERATED -->

### `telemetry.traces`

<!-- BEGIN GENERATED: telemetry.traces -->
<a id="cfg-telemetry-traces"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-telemetry-traces)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `interval` | 时长 | `"5s"` |  |
| `max_queue_bytes` | 整数，≥ 0 | `4194304` |  |
| `sample_ratio` | 数，0 到 1 |  |  |
<!-- END GENERATED -->

### `telemetry.metrics`

<!-- BEGIN GENERATED: telemetry.metrics -->
<a id="cfg-telemetry-metrics"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-telemetry-metrics)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `interval` | 时长 | `"30s"` |  |
<!-- END GENERATED -->

## 上限

限制客户端能让 akit 为其保留多少资源，作用于所有监听器：最大的请求头（`max_header_bytes`，超出答 431）和请求体
（`max_body_bytes`，超出答 413）、同时打开的客户端连接数（`max_conns`；akit 到上游的连接不计入）、一个连接可为其客户端
排队的字节数（`max_write_queue_bytes`）、所有客户端合计等待的字节数（`max_pending_bytes`，默认为内存的一半：超过后每个
连接都停止读，直到有数据发出），以及客户端可以不读响应多久（`write_stall_timeout`）。`max_conns`、`max_pending_bytes` 和
`max_write_queue_bytes` 在启动时生效；重载改变它们时会给出警告。[`body_limit`](#body_limit) 中间件可以进一步限制某条
路由的请求体。

```fit
listener web :8080
route { handler respond }

limits {
	max_header_bytes 64KiB
	max_body_bytes 100MiB
	max_conns 50000
	write_stall_timeout 1m
}
```

### `limits`

<!-- BEGIN GENERATED: limits -->
<a id="cfg-limits"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-limits)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `http2_stream_reset_burst` | 整数 |  |  |
| `http2_stream_reset_rate` | 整数 |  |  |
| `max_body_bytes` | 整数，≥ 0 | `16777216` |  |
| `max_chunks` | 整数，≥ 0 |  |  |
| `max_conns` | 整数，≥ 0 | `100000` |  |
| `max_header_bytes` | 整数，≥ 0 | `1048576` |  |
| `max_http2_streams` | 整数，≥ 0 |  |  |
| `max_pending_bytes` | 字节数或百分比 | `"50%"` | **akit：**即 akio 对监听器引擎上所有排队字节的预算（akio 的 ADR-172）：超过后，每个连接（包括到上游的连接）在当前这次读之后停止读，排队字节回落到预算的四分之三以下时全部恢复。akio 大约每毫秒汇总一次各 I/O 线程的队列，所以期间入队的数据可能略微超过预算。内存份额在 Linux 上从 `/proc/meminfo` 和 cgroup 的上限读取；其他系统（macOS）上 akit 读不到内存，份额按 256 MiB 计。 |
| `max_streamed_body_bytes` | 整数，≥ 0 | `1073741824` |  |
| `max_write_queue_bytes` | 整数，≥ 0 | `33554432` | **akit：**即 akio 的 `max_queued_bytes`：超出时 akio 拒绝这次写入（`Overloaded`）而不排队，fit 则关闭连接。 |
| `write_stall_timeout` | 时长 | `"30s"` |  |
<!-- END GENERATED -->

### `cache`

<!-- BEGIN GENERATED: cache -->
<a id="cfg-cache"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-cache)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `default_ttl` | 时长 |  |  |
| `lru` | 布尔值 | `true` |  |
| `max_size` | 整数，≥ 0 | `134217728` |  |
<!-- END GENERATED -->

## 引擎

为监听器提供服务的引擎如何设置，映射到 akio 的引擎上（[决定 028](../decisions/028-engine-on-akio.zh-CN.md)）：`event_loops`
是每个监听器的连接所用的 I/O 线程数（省略时每个核一个），`workers`、`min_workers` 和 `task_queue` 设定 akio 的逻辑池的大小，
它运行可能阻塞的工作（文件、插件、磁盘缓存），`read_buffer_size`、`write_watermark` 和 `backlog` 是 akio 自己含义相同的设置。
akit 独有的 `scheduling` 为监听器选择 akio 的 work stealing 或 event loops（[决定 092](../decisions-pending.zh-CN.md)）。
省略或为 0 时保持 akio 的默认值。fib 的 `loop_wait` 和 `poll_batch` 在 akio 中没有对应的设置，它们和 `kernel_tls_offload`
一样尚不支持。引擎在 akit 启动时设置：重载改变它时会给出警告，正在运行的设置保持不变。

```fit
listener web :8080
route { handler respond }

engine {
	event_loops 4
	workers 64
	read_buffer_size 64KiB
}
```

### `engine`

<!-- BEGIN GENERATED: engine -->
<a id="cfg-engine"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-engine)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `backlog` | 整数，≥ 0 |  | **akit：**省略或为 0 时为 akio 的 1024，而不是系统的值。 |
| `event_loops` | 整数，0 到 1024 |  | **akit：**每个监听器的 akio I/O 线程数，这些线程也运行连接的回调（fib 的事件循环只负责等待），`webrtc` 各角色的 UDP 端口也按此设置；省略或为 0 时每个核一个，而 fib 在至多 4 个 CPU 上为 1。 |
| `kernel_tls_offload` | 布尔值 |  |  |
| `loop_wait` | 字符串：`park`、`block` | `"park"` | **尚不支持**（not supported yet）：按名称拒绝。 |
| `min_workers` | 整数，≥ 0 |  | **akit：**逻辑池空闲时保留的线程数（akio 的 `min_threads`）。 |
| `poll_batch` | 整数，≥ 0 | `1024` | **尚不支持**（not supported yet）：按名称拒绝。 |
| `read_buffer_size` | 整数，0 到 67108864 | `65536` |  |
| `scheduling` | 字符串：`work_stealing`、`event_loops` |  | **akit 扩展**（[决定 092](../decisions/../decisions-pending.zh-CN.md)）。监听器的连接在 epoll 和 kqueue 上如何调度（akio 的 `Listener::scheduling`，ADR-104）。`work_stealing`：一组 worker 在任何空闲的 worker 上运行连接的每一轮（读、处理、写），缩短延迟的长尾；`event_loops`：每个连接固定在一个 I/O 线程上，每秒处理的请求更多、CPU 更少。基准主机上的 A/B（决定 092）测得 work stealing 的 p99 只有 event loops 的一半或更低，代价是静态请求每秒少 6 %、每个代理请求多 18 % 的 CPU。省略时为 akio 的默认值：work stealing，除非环境变量 `AKIO_DEFAULT_SCHEDULING=event-loops` 另有指定。io_uring 监听器无论此处如何设置都运行在 event loops 上。启动时生效，重载不改变它。fit 把它当作未知字段拒绝。 |
| `task_queue` | 整数，≥ 0 |  | **akit：**akio 逻辑池中等待线程的任务数；省略或为 0 时为 akio 的 65,536。超出时新的工作被拒绝，而不排队。 |
| `workers` | 整数，≥ 0 |  | **akit：**akio 逻辑池的最大线程数，它只运行可能阻塞的工作（文件、插件、磁盘缓存），不运行连接的回调；省略或为 0 时为 akio 的默认值（每核 8 个，至少 8 个）。 |
| `write_watermark` | 整数，≥ 0 |  | **akit：**即 akio 的 `write_high_watermark`；省略或为 0 时为 akio 的 256 KiB。降到其四分之一时恢复读取。 |
<!-- END GENERATED -->

## Admin API

Admin API 读取和替换运行中的配置：对 `/config/` 及其后的 JSON 指针执行 `GET`、`PUT`、`PATCH` 和 `DELETE`，以 `POST /load`
替换整个配置，以 `POST /reload` 重新应用运行中的配置，用 ETag（`If-Match`）防止更新丢失，查看已应用的配置（`/versions`），并以
`POST /rollback/{n}` 回滚到其中之一。带 `?dry_run=1` 的修改走完应用的完整流程，像真正应用一样应答，但不应用任何东西。它还在
`/metrics` 提供指标，在 `/config/effective` 提供合并了 provider 的生效配置，在 `/status` 提供状态，以 `POST /cache/purge` 清除
缓存，并在 `/dashboard/` 提供只读的仪表盘。不写 `admin` 时它关闭；不写地址时监听 `127.0.0.1:2019`。经 API 的修改与 SIGHUP
的重载一样应用，并共用同一份历史。

akit 在回环地址或 Unix 套接字上提供 API，或者在有 TLS（`cert_file`、`key_file`，以及用于客户端证书的 `client_ca_file`）和令牌时在非回环地址上提供（I92）；`token_file` 要求每个请求带上 bearer 令牌；`access`
指定它为哪些客户端地址提供服务（[访问控制列表](#访问控制列表)），并随每次应用的配置生效。[控制台](#控制台)已支持（I89）；store、助手和集群管理尚不支持。[Admin API 指南](../guides/admin-api.zh-CN.md)有完整的介绍。

```fit
admin {
	address 127.0.0.1:2019
	token_file admin.token
	history 20
}

route { match { host example.com }; handler respond { body hello } }
```

### `admin`

<!-- BEGIN GENERATED: admin -->
<a id="cfg-admin"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-admin)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `access` | [对象](#cfg-admin-access) |  |  |
| `address` | 字符串 | `"127.0.0.1:2019"` | **akit：**Unix 套接字（`unix/<路径>`）的权限设为 0600。 |
| `assistant` | [对象](#cfg-admin-assistant) |  | **akit：**按 fit 的方式读取和检查（I160）。控制台以模块 `ai` 提供助手；“设置”页把设置连同各提供方的密钥整体保存到存储的 `assistant` 分区（fit 的文档），此后从那里读取（决定 044）。密钥从不应答、记录日志或导出。没有 `admin.store` 时设置取自本成员，无法从页面保存；密钥则来自 `api_key_env`。 |
| `cert_file` | 字符串 |  | **akit：**在控制线程上，带 `-watch-certs`（默认开启）时每个 `-watch-interval` 查看一次这些文件，而不是像 fit 那样在握手时查看；文件保持 500ms 不变后加载；SIGHUP 也会重新读取（I94）。新连接得到新证书；加载失败的文件记录到 `admin` 日志器，正在使用的证书保留。 |
| `client_ca_file` | 字符串 |  | **akit：**与 `cert_file` 一起重新读取（I94）：新连接按新的 CA 检查。 |
| `cluster` | [对象](#cfg-admin-cluster) |  | **akit：**按 fit 的方式读取和检查（I130）；管理端自 I132 起运行，其链接监听（`link_address`）自 I139b 起运行。管理端把成员保存在存储的 `cluster` 分区，即 fit 的文档（决定 041）。 |
| `cluster_member` | [对象](#cfg-admin-cluster-member) |  | **akit：**按 fit 的方式读取和检查（I130）；自 I139b 起 `akit run` 向管理端外连，把注册得到的凭据保存在存储的 `cluster_member` 分区，或在配置旁的 `akit.cluster-member`（fit 的 `.cluster-member`）。Admin API 必须监听 TCP：它回答管理端的调用（决定待定行 93）。 |
| `console` | [对象](#cfg-admin-console) |  |  |
| `disable_dashboard` | 布尔值 |  |  |
| `history` | 整数，≥ 0 | `10` |  |
| `key_file` | 字符串 |  |  |
| `max_config_bytes` | 整数，≥ 0 | `4194304` |  |
| `max_conns` | 整数，≥ 0 | `16` |  |
| `mptcp` | 布尔值 |  | **尚不支持**（not supported yet）：按名称拒绝。 |
| `node_id` | 字符串 |  | **akit：**从 I130 起读取；从 I131 起由 `GET /node` 回答。没有它时，配置旁的文件为 `akit.node-id`（fit 的 `fit.node-id`）。 |
| `store` | [对象](#cfg-admin-store) |  | **akit：**文件即 fit 的 `fitstore` 格式，逐字节相同（其魔数仍为 `FITSTORE`）：fit 能打开 akit 的 store，akit 也能打开 fit 的，两者可轮流从同一个 store 运行。`akit run` 把配置保存在其中（I93b），每次启动时合并到配置文件之上；`akit store export` 和 `import` 读写它。没有 `admin.store` 时，`akit run -admin` 同 fit 在配置文件旁边保存一个（I93c）。 |
| `token_file` | 字符串 |  | **akit：**在 akit 启动时读取。 |
| `tunnel` | [对象](#cfg-admin-tunnel) |  |  |
<!-- END GENERATED -->

### 控制台

`admin.console` 提供控制台：需要用户名和密码登录的网页，从中读取和修改运行中的配置；它监听自己的地址（默认
`127.0.0.1:2020`），用 `cert_file` 和 `key_file` 提供 TLS，非回环地址必须有它们。用户是一个名字和一个 bcrypt 哈希，即
`akit hash-password` 打印的哈希；密码从不以明文写出。一个客户端地址 15 分钟内登录失败 5 次即被拒绝 15 分钟；会话在
`session_timeout` 内没有请求或总计超过 `session_lifetime` 时结束。控制台在进程内调用 Admin API，因此必须有 `admin`；同
`admin` 的其余部分，它的设置在 akit 启动时读取，只有 `access` 随每次应用的配置变化。[控制台指南](../guides/console.zh-CN.md)
有完整介绍。

```fit
admin {
	console {
		address 127.0.0.1:2020
		users { username admin; password_hash "$2b$10$BnL9RRJoyXb.4XE2fYkhbuZmsS45tlwTM/ip3LmJmAW7ybYRggFd." }
		access { allow 127.0.0.1 ::1 }
	}
}
```

### `admin.tunnel`

<!-- BEGIN GENERATED: admin.tunnel -->
<a id="cfg-admin-tunnel"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-admin-tunnel)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 |  |  |
| `cert` | 字符串 | `"admin"` |  |
| `cert_file` | 字符串 |  |  |
| `client_ca_file` | 字符串 |  |  |
| `enabled` | 布尔值 |  |  |
| `key_file` | 字符串 |  |  |
| `max_conns` | 整数，≥ 0 | `16` |  |
<!-- END GENERATED -->

### `admin.console`

<!-- BEGIN GENERATED: admin.console -->
<a id="cfg-admin-console"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-admin-console)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `users` | [对象](#cfg-admin-console-users)的列表 | 必填 |  |
| `access` | [对象](#cfg-admin-console-access) |  |  |
| `address` | 字符串 | `"127.0.0.1:2020"` |  |
| `cert_file` | 字符串 |  | **akit：**文件变化时重新读取，与 `admin.cert_file` 相同（I94）：续期的证书无需重启即提供给新连接；fit 只在启动时读取。 |
| `key_file` | 字符串 |  |  |
| `max_conns` | 整数，≥ 0 | `32` |  |
| `max_sessions` | 整数，≥ 0 | `64` |  |
| `mptcp` | 布尔值 |  | **尚不支持**（not supported yet）：按名称拒绝。 |
| `session_lifetime` | 时长 | `"12h"` |  |
| `session_timeout` | 时长 | `"30m"` |  |
<!-- END GENERATED -->

### `admin.console.users[]`

<!-- BEGIN GENERATED: admin.console.users[] -->
<a id="cfg-admin-console-users"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-admin-console-users)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `password_hash` | 字符串 | 必填 | **akit：**由 `akit hash-password` 生成；fit 的哈希原样可用。 |
| `username` | 字符串 | 必填 |  |
<!-- END GENERATED -->

### `admin.console.access`

<!-- BEGIN GENERATED: admin.console.access -->
<a id="cfg-admin-console-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-admin-console-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `admin.store`

加密的 store（I93–I93c）：即 fit 的 `fitstore` 文件，`akit run` 把配置保存在其中，`akit store export` 打印其内容，`akit store
import` 把配置封存进去。有 store 时，akit 运行的配置是每次启动时把其内容合并到配置文件之上的结果，以其值为准（store 还不存在时由配置
文件播种），每个应用的配置（Admin API 的、控制台的、回滚、重新读取 store 的 SIGHUP）都写入其中；`admin` 留在本文件中，从不进入
store，设置它的配置被拒绝；`-watch` 被拒绝。控制台的密码修改保存在其中、配置旁边。打不开的 store（密码错误、改动了一个字节）使
akit 无法启动。

没有 `admin.store` 时，经 `-c` 给出的 `.store` 文件就是 store，配置文件旁边的 store（`site.json` 对应 `site.store`，没有文件时为
`akit.store`）存在后或由 `akit run -admin` 创建后也是；其密码为 `$AKIT_STORE_PASSWORD`，否则为旁边的密钥文件（`site.store.key`），
两者都不存在时生成，0600，内容随机，同 fit。

```fit
admin { store { path /var/lib/akit/akit.store; password_env AKIT_STORE_PASSWORD } }
```

<!-- BEGIN GENERATED: admin.store -->
<a id="cfg-admin-store"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-admin-store)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `password` | 字符串 |  |  |
| `password_env` | 字符串 |  |  |
| `password_file` | 字符串 |  |  |
<!-- END GENERATED -->

### `admin.cluster`

集群管理（I130–I139c，[决定 041](../decisions/041-cluster-management.zh-CN.md)）：本 akit 在控制台的集群页面中管理其他 akit（即
成员），把它们的 URL 和凭据保存在自己的存储中，每 `poll_interval` 读取一次每个成员的状态。它需要提供页面的 `admin.console`，以及
存储（`admin.store`，或 `akit run` 在配置旁保存的存储），由 `akit run` 检查。成员的 API 是 fit 的，因此 akit 和 fit 成员可以
共用任一种管理端。在 I132 运行管理端之前，`akit run` 拒绝它。

```fit
admin {
	console { users { username ada; password_hash "$2b$10$..." } }
	cluster { poll_interval 10s; max_concurrency 8 }
}
```

<!-- BEGIN GENERATED: admin.cluster -->
<a id="cfg-admin-cluster"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-admin-cluster)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `admins` | 字符串的列表 |  |  |
| `link_address` | 字符串 |  |  |
| `link_url` | 字符串 |  |  |
| `max_concurrency` | 整数，0 到 256 | `8` |  |
| `max_nodes` | 整数，0 到 10000 | `256` |  |
| `max_response_bytes` | 整数，0 到 67108864 | `4194304` |  |
| `poll_interval` | 时长 | `"10s"` |  |
| `timeout` | 时长 | `"10s"` |  |
<!-- END GENERATED -->

### `admin.cluster_member`

本 akit 主动外连到管理端（fit 的 I149，akit 的 I139b），用于 NAT 之后的成员：即管理端"通过注册添加"给出的那一行，其 token 为
`akite1.<id>.<secret>`（fit 的 `fite1.` 改名：fit 管理端生成的 token 改用 akit 的前缀书写，ID 和密钥不变）。在 I139b 之前，
`akit run` 拒绝它。

<!-- BEGIN GENERATED: admin.cluster_member -->
<a id="cfg-admin-cluster-member"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-admin-cluster-member)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `fingerprint` | 字符串 | 必填 |  |
| `manager` | 字符串 | 必填 |  |
| `token` | 字符串 |  | **akit：**akit 的前缀为 `akite1.`，即 fit 的 `fite1.` 改名（决定 037）：fit 管理端生成的 token 写作 `akite1.<id>.<secret>`。 |
| `token_file` | 字符串 |  |  |
<!-- END GENERATED -->

### `admin.assistant`

控制台的助手（I160–I169，[决定 044](../decisions/044-assistant.zh-CN.md)）：控制台每个页面旁的对话面板，读取 akit 运行的内容、
加以解释，并起草由人应用的改动。它是 `providers` 所列模型 API 的客户端，自己不是模型；它需要 `admin.console`，由其页面以模块 `ai`
提供，不写时关闭。密钥不写在这里："设置"页把它们保存在存储中，或由 `api_key_env` 指定保存密钥的环境变量。页面保存之后，设置取自存储
（其 `assistant` 分区，即 fit 的文档），本成员只是最初的设置。

```fit
admin {
	console { users { username ada; password_hash "$2b$10$..." } }
	assistant {
		providers { name local; kind openai_compatible; base_url "http://127.0.0.1:8000/v1"; models { name qwen } }
		users { username ada; level apply }
	}
}
```

<!-- BEGIN GENERATED: admin.assistant -->
<a id="cfg-admin-assistant"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-admin-assistant)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `data` | [对象](#cfg-admin-assistant-data) |  |  |
| `default_level` | 字符串：`off`、`read`、`edit`、`propose`、`apply`、`write` | `"edit"` |  |
| `default_model` | [对象](#cfg-admin-assistant-default-model) |  |  |
| `enabled` | 布尔值 |  |  |
| `limits` | [对象](#cfg-admin-assistant-limits) |  |  |
| `mcp` | [对象](#cfg-admin-assistant-mcp) |  | **akit：**与 fit 相同（I166）：控制台地址上 `/mcp` 处的 Streamable HTTP，支持 2026-07-28 修订版以及 2025-03-26 至 2025-11-25 的会话；资源为 `akit://`，akit 的令牌以 `akitmcp_` 开头（从 fit 迁来的存储中由 fit 创建的 `fitmcp_` 令牌照样可用；fit 不接受 akit 的令牌）。 |
| `params` | [对象](#cfg-admin-assistant-params) |  |  |
| `providers` | [对象](#cfg-admin-assistant-providers)的列表 |  |  |
| `users` | [对象](#cfg-admin-assistant-users)的列表 |  |  |
<!-- END GENERATED -->

<!-- BEGIN GENERATED: admin.assistant.providers[] -->
<a id="cfg-admin-assistant-providers"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-admin-assistant-providers)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `kind` | 字符串：`anthropic`、`openai`、`openai_responses`、`gemini`、`azure_openai`、`ollama`、`openai_compatible`、`llm_proxy` | 必填 |  |
| `name` | 字符串 | 必填 |  |
| `api_key_env` | 字符串 |  |  |
| `api_version` | 字符串 |  |  |
| `base_url` | 字符串 |  |  |
| `connect_timeout` | 时长 | `"10s"` |  |
| `first_byte_timeout` | 时长 | `"2m"` |  |
| `headers` | 值为字符串的映射 |  |  |
| `idle_timeout` | 时长 | `"1m"` |  |
| `models` | [对象](#cfg-admin-assistant-providers-models)的列表 |  |  |
| `retries` | 整数，0 到 5 | `2` |  |
| `timeout` | 时长 | `"10m"` |  |
<!-- END GENERATED -->

<!-- BEGIN GENERATED: admin.assistant.providers[].models[] -->
<a id="cfg-admin-assistant-providers-models"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-admin-assistant-providers-models)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `name` | 字符串 | 必填 |  |
| `context` | 整数，≥ 0 |  |  |
| `tools` | 布尔值 | `true` |  |
<!-- END GENERATED -->

<!-- BEGIN GENERATED: admin.assistant.default_model -->
<a id="cfg-admin-assistant-default-model"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-admin-assistant-default-model)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `model` | 字符串 | 必填 |  |
| `provider` | 字符串 | 必填 |  |
<!-- END GENERATED -->

<!-- BEGIN GENERATED: admin.assistant.params -->
<a id="cfg-admin-assistant-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-admin-assistant-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `max_output_tokens` | 整数，≥ 0 | `4096` |  |
| `temperature` | 数，0 到 2 |  |  |
| `thinking` | 字符串：`off`、`low`、`medium`、`high` | `"off"` |  |
<!-- END GENERATED -->

<!-- BEGIN GENERATED: admin.assistant.limits -->
<a id="cfg-admin-assistant-limits"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-admin-assistant-limits)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `max_audit_entries` | 整数，≥ 0 | `1000` |  |
| `max_concurrent_chats` | 整数，≥ 0 | `4` |  |
| `max_conversations` | 整数，≥ 0 | `50` |  |
| `max_stream_bytes` | 整数，≥ 0 | `8388608` |  |
| `max_tokens_per_day` | 整数，≥ 0 | `1000000` |  |
| `max_tool_calls` | 整数，≥ 0 | `16` |  |
| `max_tool_result_bytes` | 整数，≥ 0 | `32768` |  |
| `max_turns` | 整数，≥ 0 | `40` |  |
<!-- END GENERATED -->

<!-- BEGIN GENERATED: admin.assistant.data -->
<a id="cfg-admin-assistant-data"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-admin-assistant-data)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `redact` | 字符串的列表 |  |  |
| `send_access_log` | 布尔值 |  |  |
| `send_logs` | 布尔值 |  |  |
| `send_records` | 布尔值 |  |  |
| `send_subjects` | 布尔值 |  |  |
<!-- END GENERATED -->

<!-- BEGIN GENERATED: admin.assistant.users[] -->
<a id="cfg-admin-assistant-users"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-admin-assistant-users)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `level` | 字符串：`off`、`read`、`edit`、`propose`、`apply`、`write` | 必填 |  |
| `username` | 字符串 | 必填 |  |
<!-- END GENERATED -->

<!-- BEGIN GENERATED: admin.assistant.mcp -->
<a id="cfg-admin-assistant-mcp"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-admin-assistant-mcp)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `max_calls_per_minute` | 整数，0 到 6000 | `120` |  |
| `max_concurrent_calls` | 整数，0 到 64 | `4` |  |
| `max_request_bytes` | 整数，0 到 8388608 | `1048576` |  |
| `max_sessions` | 整数，≥ 0 | `4` |  |
| `max_token_days` | 整数，0 到 3650 | `90` |  |
| `max_tokens_per_user` | 整数，≥ 0 | `10` |  |
| `session_idle_timeout` | 时长 | `"1h"` |  |
<!-- END GENERATED -->

## 默认 HTTPS

不写监听器的配置在 443 上以 HTTPS 提供服务，证书由 [ACME](#acme) 为其路由匹配的主机名申请；并在 80 上提供 HTTP，用于跳转到
HTTPS（308）和应答 ACME 的 HTTP-01 验证。写成空 `tls` 的监听器获得其所服务路由的证书。`auto_https` 可以关闭它、关闭跳转或
改变端口。公共 CA 不签发证书的名称（`localhost`、IP 地址、`*.internal`、通配符）不会获得证书。详见
[HTTPS 指南](../guides/https.zh-CN.md)。

```fit
auto_https { disable_redirects true; https_port 8443 }
route { match { host example.com }; handler respond { body hello } }
```

### `auto_https`

<!-- BEGIN GENERATED: auto_https -->
<a id="cfg-auto-https"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-auto-https)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `disable` | 布尔值 |  |  |
| `disable_redirects` | 布尔值 |  |  |
| `http_port` | 整数，0 到 65535 | `80` |  |
| `https_port` | 整数，0 到 65535 | `443` |  |
<!-- END GENERATED -->

## 指标

按监听器和路由统计请求数和耗时，供 Admin API 的 `/metrics` 以 Prometheus 文本格式提供；不开启它时，`/metrics` 仍提供 akit 的
其余指标（上游、证书、连接、重载、akio 引擎）。它让每个请求多一点开销，所以不写时关闭，并且需要 `admin`。它没有字段：`{}`
即开启。

```fit
admin {}
metrics {}
listener web :8080
route { handler respond }
```

## ACME

如何用 ACME 申请和续期证书，用于默认 HTTPS 和监听器 `tls.acme` 列出的名称：CA 的目录（默认是 Let's Encrypt）、账户的邮箱、
账户和证书保存在哪里（一个目录，或供多台主机上的实例共享的 Redis、etcd 或 Consul，即 `shared_storage`）、应答哪些验证
（HTTP-01 和 TLS-ALPN-01），以及 `on_demand`：在握手时申请证书前先询问谁。证书按其有效期或 CA 的续期信息（ARI）续期，并装订
OCSP 响应。在 akit 启动时读取；申请、续期以及等待证书的握手都不会占用 I/O 线程。

```fit
acme {
	email ops@example.com
	directory https://acme-staging-v02.api.letsencrypt.org/directory
	storage acme
	on_demand { ask http://localhost:5555/allowed }
}

listener https :443 { tls { on_demand true } }

route { handler respond { body hello } }
```

### `acme`

<!-- BEGIN GENERATED: acme -->
<a id="cfg-acme"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-acme)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `ca_file` | 字符串 |  |  |
| `challenges` | 字符串：`http-01`、`tls-alpn-01`的列表 | `["http-01", "tls-alpn-01"]` |  |
| `directory` | 字符串 | `"https://acme-v02.api.letsencrypt.org/directory"` |  |
| `email` | 字符串 |  |  |
| `external_account_binding` | [对象](#cfg-acme-external-account-binding) |  |  |
| `max_concurrent` | 整数，≥ 0 | `2` |  |
| `on_demand` | [对象](#cfg-acme-on-demand) |  |  |
| `request_timeout` | 时长 | `"30s"` |  |
| `shared_storage` | [对象](#cfg-acme-shared-storage) |  |  |
| `storage` | 字符串 |  | **akit：**不写时为 `$XDG_DATA_HOME/akit` 或 `~/.local/share/akit`：akit 自己的目录，而不是 fit 的；除非 `storage` 指向同一目录，两者不共享账户和证书。 |
| `timeout` | 时长 | `"10m"` |  |
<!-- END GENERATED -->

### `acme.external_account_binding`

<!-- BEGIN GENERATED: acme.external_account_binding -->
<a id="cfg-acme-external-account-binding"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-acme-external-account-binding)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `hmac_key` | 字符串 | 必填 |  |
| `kid` | 字符串 | 必填 |  |
<!-- END GENERATED -->

### `acme.on_demand`

<!-- BEGIN GENERATED: acme.on_demand -->
<a id="cfg-acme-on-demand"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-acme-on-demand)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `ask` | 字符串 | 必填 |  |
| `idle_timeout` | 时长 | `"168h"` |  |
| `interval` | 时长 | `"1m"` |  |
| `max_names` | 整数，≥ 0 | `1000` |  |
| `rate` | 整数，≥ 0 | `10` |  |
| `timeout` | 时长 | `"10s"` |  |
<!-- END GENERATED -->

### `acme.shared_storage`

`redis`、`etcd` 和 `consul` 之一。一个实例持有存储中的租约锁申请证书，其他实例从存储中取用；每个验证的应答也保存在那里，
因此 CA 访问到哪个实例，哪个实例就能应答。

```fit
acme {
	email ops@example.com
	shared_storage {
		redis { address redis:6379 }
	}
}

route { match { host example.com }; handler respond { body hello } }
```

<!-- BEGIN GENERATED: acme.shared_storage -->
<a id="cfg-acme-shared-storage"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-acme-shared-storage)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `consul` | [对象](#cfg-acme-shared-storage-consul) |  |  |
| `etcd` | [对象](#cfg-acme-shared-storage-etcd) |  |  |
| `lock_ttl` | 时长 | `"30s"` |  |
| `prefix` | 字符串 | `"akit/"` | **akit：**fit 的默认值是 `fit/`，已改名（决定 037）。 |
| `redis` | [对象](#cfg-acme-shared-storage-redis) |  |  |
| `request_timeout` | 时长 | `"10s"` |  |
<!-- END GENERATED -->

### `acme.shared_storage.redis`

<!-- BEGIN GENERATED: acme.shared_storage.redis -->
<a id="cfg-acme-shared-storage-redis"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-acme-shared-storage-redis)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | `"127.0.0.1:6379"` |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `db` | 整数，≥ 0 |  |  |
| `key_file` | 字符串 |  |  |
| `password_file` | 字符串 |  |  |
| `tls` | 布尔值 |  |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `acme.shared_storage.etcd`

<!-- BEGIN GENERATED: acme.shared_storage.etcd -->
<a id="cfg-acme-shared-storage-etcd"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-acme-shared-storage-etcd)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `endpoints` | 字符串的列表 | `["http://127.0.0.1:2379"]` |  |
| `key_file` | 字符串 |  |  |
| `password_file` | 字符串 |  |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `acme.shared_storage.consul`

<!-- BEGIN GENERATED: acme.shared_storage.consul -->
<a id="cfg-acme-shared-storage-consul"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-acme-shared-storage-consul)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `datacenter` | 字符串 |  |  |
| `endpoint` | 字符串 | `"http://127.0.0.1:8500"` |  |
| `key_file` | 字符串 |  |  |
| `token_file` | 字符串 |  |  |
<!-- END GENERATED -->

## Provider

Provider 从配置之外添加监听器、路由、上游和服务，并跟随其变化：Docker 容器的标签、Consul 目录的标签、Consul KV 或 etcd 中的
键，以及 Kubernetes 集群的 Gateway API 资源和 Ingress。配置中写的内容优先于所有 provider，排在前面的 provider 优先于后面的；
Admin API 的 `/config/effective` 给出合并的结果及每一部分的来源。每个 provider 的部分作为它自己的版本应用。在 akit 启动时读取。

```fit
listener web :80

provider { docker { endpoint unix:///var/run/docker.sock } }
provider kv { etcd { endpoints http://etcd:2379; prefix akit/ } }
```

### `providers[]`

<!-- BEGIN GENERATED: providers[] -->
<a id="cfg-providers"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-providers)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `consul` | [对象](#cfg-providers-consul) |  |  |
| `consul_kv` | [对象](#cfg-providers-consul-kv) |  |  |
| `docker` | [对象](#cfg-providers-docker) |  |  |
| `etcd` | [对象](#cfg-providers-etcd) |  |  |
| `kubernetes` | [对象](#cfg-providers-kubernetes) |  |  |
| `name` | 字符串 |  |  |
<!-- END GENERATED -->

### `providers[].docker`

<!-- BEGIN GENERATED: providers[].docker -->
<a id="cfg-providers-docker"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-providers-docker)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `endpoint` | 字符串 | `"unix:///var/run/docker.sock"` |  |
| `expose_all` | 布尔值 |  |  |
| `label_prefix` | 字符串 | `"akit"` | **akit：**fit 的默认值是 `fit`，已改名（决定 037）。 |
| `max_containers` | 整数，≥ 0 | `1000` |  |
| `network` | 字符串 |  |  |
| `refresh_interval` | 时长 | `"30s"` |  |
| `request_timeout` | 时长 | `"10s"` |  |
| `use_published_ports` | 布尔值 |  |  |
<!-- END GENERATED -->

### `providers[].consul`

<!-- BEGIN GENERATED: providers[].consul -->
<a id="cfg-providers-consul"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-providers-consul)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `datacenter` | 字符串 |  |  |
| `endpoint` | 字符串 | `"http://127.0.0.1:8500"` |  |
| `expose_all` | 布尔值 |  |  |
| `key_file` | 字符串 |  |  |
| `max_services` | 整数，≥ 0 | `1000` |  |
| `refresh_interval` | 时长 | `"30s"` |  |
| `request_timeout` | 时长 | `"10s"` |  |
| `tag_prefix` | 字符串 | `"akit"` | **akit：**fit 的默认值是 `fit`，已改名（决定 037）。 |
| `token_file` | 字符串 |  |  |
<!-- END GENERATED -->

### `providers[].consul_kv`

<!-- BEGIN GENERATED: providers[].consul_kv -->
<a id="cfg-providers-consul-kv"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-providers-consul-kv)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `datacenter` | 字符串 |  |  |
| `endpoint` | 字符串 | `"http://127.0.0.1:8500"` |  |
| `key_file` | 字符串 |  |  |
| `max_keys` | 整数，≥ 0 | `1000` |  |
| `prefix` | 字符串 | `"akit/"` | **akit：**fit 的默认值是 `fit/`，已改名（决定 037）。 |
| `refresh_interval` | 时长 | `"30s"` |  |
| `request_timeout` | 时长 | `"10s"` |  |
| `token_file` | 字符串 |  |  |
<!-- END GENERATED -->

### `providers[].etcd`

<!-- BEGIN GENERATED: providers[].etcd -->
<a id="cfg-providers-etcd"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-providers-etcd)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `endpoints` | 字符串的列表 | `["http://127.0.0.1:2379"]` |  |
| `key_file` | 字符串 |  |  |
| `max_keys` | 整数，≥ 0 | `1000` |  |
| `password_file` | 字符串 |  |  |
| `prefix` | 字符串 | `"akit/"` | **akit：**fit 的默认值是 `fit/`，已改名（决定 037）。 |
| `refresh_interval` | 时长 | `"30s"` |  |
| `request_timeout` | 时长 | `"10s"` |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `providers[].kubernetes`

列出并监视 akit 的 GatewayClass 下的 Gateway API Gateway 及其 HTTPRoute、GRPCRoute、TLSRoute、TCPRoute 和 UDPRoute，以及 akit
的 IngressClass 下的 Ingress，把请求发给其 Service 的就绪端点；Gateway API 的状态会写回。

```fit
provider k8s {
	kubernetes {
		namespaces default
		ingress { http_port 8080; https_port 8443 }
	}
}
```

<!-- BEGIN GENERATED: providers[].kubernetes -->
<a id="cfg-providers-kubernetes"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-providers-kubernetes)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `addresses` | 字符串的列表 |  |  |
| `allow_external_name_services` | 布尔值 |  |  |
| `backends` | 字符串：`endpoints`、`cluster_ip` | `"endpoints"` |  |
| `certificates_dir` | 字符串 |  |  |
| `context` | 字符串 |  |  |
| `controller_name` | 字符串 | `"lesismal.github.io/akit"` | **akit：**fit 的默认值是 `lesismal.github.io/fit`，已改名（决定 037）。 |
| `ingress` | [对象](#cfg-providers-kubernetes-ingress) |  |  |
| `kubeconfig` | 字符串 |  |  |
| `listen_host` | 字符串 |  |  |
| `max_objects` | 整数，≥ 0 | `10000` |  |
| `namespaces` | 字符串的列表 |  |  |
| `request_timeout` | 时长 | `"10s"` |  |
<!-- END GENERATED -->

### `providers[].kubernetes.ingress`

<!-- BEGIN GENERATED: providers[].kubernetes.ingress -->
<a id="cfg-providers-kubernetes-ingress"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-providers-kubernetes-ingress)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `http_port` | 整数 | `80` |  |
| `https_port` | 整数 | `443` |  |
<!-- END GENERATED -->

## 隧道

`tunnel` 包含 fit 的隧道角色（[fit 的指南](https://github.com/lesismal/fit/blob/main/docs/tunnel.zh-CN.md)）：
node 和 proxy 主动连接的 hub（`tunnel.hub`）；位于其所能访问的 TCP 服务旁的 node（`tunnel.node`），它只连接这些地址；
以及 proxy（`tunnel.proxy`），它为每个转发监听一个本地地址，把每个连接经由 hub 隧道到某个 node 的服务。进程运行其配置
设置的每个角色，可以有网关路由，也可以没有。链路基于 `tls://`、`wss://` 或 `quic://`，hub 的证书由 `pin` 或 `ca_file`
检查；`tcp://` 和 `ws://` 只能在回环地址上或带 `body_password` 使用。node 和 proxy 用 hub 签发的 token
`akitt1.<id>.<secret>`（I99）注册，或者用已弃用的 hub 共享 `password`。akit 像 fit 一样读取并检查这些角色（I98）；
`akit run` 运行它们（I100–I103b），hub 的 `console_socket` 和 proxy 的 `web_proxies` 使用 fit 的密封 WebSocket；
在 I109 提供角色页面之前，`akit run` 拒绝各角色的 `console`（以及承载这些页面的 hub 的 `console_socket`）。

```fit
tunnel {
	hub {
		name hub
		body_password a-body-password
		listeners { protocol tls; address :7000 }
	}
}
```

### `tunnel`

<!-- BEGIN GENERATED: tunnel -->
<a id="cfg-tunnel"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `hub` | [对象](#cfg-tunnel-hub) |  |  |
| `node` | [对象](#cfg-tunnel-node) |  |  |
| `proxy` | [对象](#cfg-tunnel-proxy) |  |  |
<!-- END GENERATED -->

### `tunnel.hub`

<!-- BEGIN GENERATED: tunnel.hub -->
<a id="cfg-tunnel-hub"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-hub)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `access` | [对象](#cfg-tunnel-hub-access) |  |  |
| `allow_proxy_services` | 布尔值 |  |  |
| `body_password` | 字符串 |  |  |
| `call_timeout` | 时长 | `"15s"` |  |
| `console` | [对象](#cfg-tunnel-hub-console) |  | **akit：**在 I109 提供角色页面之前 `akit run` 拒绝它；`akit validate` 会检查它。hub 的 `console_socket` 承载这些页面，因此随之被拒绝。 |
| `console_socket` | [对象](#cfg-tunnel-hub-console-socket) |  | **akit：**逐字节等同 fit 的密封 WebSocket（I103b）：fit 的 proxy 的 web 代理可连到 akit 的 hub，akit 的也可连到 fit 的。它拨向 hub 的 `console.address`，而在 I109 在那里提供页面之前 `akit run` 拒绝该字段。被拒绝或失败的 WebSocket 收到关闭帧，而 fit 直接中止（akio API 请求 A238）。 |
| `listeners` | [对象](#cfg-tunnel-hub-listeners)的列表 |  |  |
| `max_links` | 整数，≥ 0 | `1024` |  |
| `max_links_per_peer` | 整数，≥ 0 | `128` |  |
| `max_peers` | 整数，≥ 0 | `1024` |  |
| `max_tunnels` | 整数，≥ 0 | `16384` |  |
| `max_unregistered` | 整数，≥ 0 | `256` |  |
| `max_unregistered_per_ip` | 整数，≥ 0 | `32` |  |
| `name` | 字符串 |  |  |
| `password` | 字符串 |  |  |
| `quic` | [对象](#cfg-tunnel-hub-quic) |  |  |
| `register_timeout` | 时长 | `"10s"` |  |
| `tokens` | [对象](#cfg-tunnel-hub-tokens)的列表 |  |  |
<!-- END GENERATED -->

### `tunnel.hub.listeners[]`

<!-- BEGIN GENERATED: tunnel.hub.listeners[] -->
<a id="cfg-tunnel-hub-listeners"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-hub-listeners)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | 必填 |  |
| `protocol` | 字符串：`tcp`、`tls`、`ws`、`wss`、`quic`、`kcp`、`h2`、`h2c` | 必填 |  |
| `cert_file` | 字符串 |  |  |
| `key_file` | 字符串 |  |  |
| `path` | 字符串 | `"/tunnel"` |  |
<!-- END GENERATED -->

### `tunnel.hub.console_socket`

<!-- BEGIN GENERATED: tunnel.hub.console_socket -->
<a id="cfg-tunnel-hub-console-socket"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-hub-console-socket)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | 必填 |  |
| `max_conns` | 整数，≥ 0 | `32` |  |
| `password` | 字符串 |  |  |
<!-- END GENERATED -->

### `tunnel.hub.quic`

<!-- BEGIN GENERATED: tunnel.hub.quic -->
<a id="cfg-tunnel-hub-quic"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-hub-quic)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `cert` | 字符串 |  |  |
| `handshake_timeout` | 时长 | `"10s"` |  |
| `idle_timeout` | 时长 | `"30s"` |  |
| `keep_alive` | 时长 | `"10s"` |  |
| `key` | 字符串 |  |  |
| `max_handshakes` | 整数，≥ 0 | `64` |  |
<!-- END GENERATED -->

### `tunnel.hub.tokens[]`

<!-- BEGIN GENERATED: tunnel.hub.tokens[] -->
<a id="cfg-tunnel-hub-tokens"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-hub-tokens)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `hash` | 字符串 | 必填 |  |
| `id` | 字符串 | 必填 |  |
| `name` | 字符串 | 必填 |  |
| `created_at` | 整数，≥ 0 |  |  |
| `expires_at` | 整数，≥ 0 |  |  |
| `members` | 字符串的列表 |  |  |
| `note` | 字符串 |  |  |
<!-- END GENERATED -->

### `tunnel.hub.access`

<!-- BEGIN GENERATED: tunnel.hub.access -->
<a id="cfg-tunnel-hub-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-hub-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `tunnel.hub.console`

<!-- BEGIN GENERATED: tunnel.hub.console -->
<a id="cfg-tunnel-hub-console"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-hub-console)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | 必填 |  |
| `users` | [对象](#cfg-tunnel-hub-console-users)的列表 | 必填 |  |
| `access` | [对象](#cfg-tunnel-hub-console-access) |  |  |
| `cert_file` | 字符串 |  |  |
| `key_file` | 字符串 |  |  |
| `max_conns` | 整数，≥ 0 | `32` |  |
| `max_sessions` | 整数，≥ 0 | `64` |  |
| `mptcp` | 布尔值 |  | **尚不支持**（not supported yet）：按名称拒绝。 |
| `session_lifetime` | 时长 | `"12h"` |  |
| `session_timeout` | 时长 | `"30m"` |  |
<!-- END GENERATED -->

### `tunnel.hub.console.users[]`

<!-- BEGIN GENERATED: tunnel.hub.console.users[] -->
<a id="cfg-tunnel-hub-console-users"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-hub-console-users)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `password_hash` | 字符串 | 必填 |  |
| `username` | 字符串 | 必填 |  |
<!-- END GENERATED -->

### `tunnel.hub.console.access`

<!-- BEGIN GENERATED: tunnel.hub.console.access -->
<a id="cfg-tunnel-hub-console-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-hub-console-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `tunnel.node`

<!-- BEGIN GENERATED: tunnel.node -->
<a id="cfg-tunnel-node"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-node)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow_hub_services` | 布尔值 |  |  |
| `console` | [对象](#cfg-tunnel-node-console) |  | **akit：**在 I109 提供角色页面之前 `akit run` 拒绝它；`akit validate` 会检查它。 |
| `dial_timeout` | 时长 | `"5s"` |  |
| `hubs` | [对象](#cfg-tunnel-node-hubs)的列表 |  |  |
| `idle_timeout` | 时长 | `"2h"` |  |
| `max_tunnels` | 整数，≥ 0 | `4096` |  |
| `meta` | 值为字符串的映射 |  |  |
| `name` | 字符串 |  |  |
| `services` | [对象](#cfg-tunnel-node-services)的列表 |  |  |
<!-- END GENERATED -->

### `tunnel.node.hubs[]`

<!-- BEGIN GENERATED: tunnel.node.hubs[] -->
<a id="cfg-tunnel-node-hubs"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-node-hubs)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `endpoints` | [对象](#cfg-tunnel-node-hubs-endpoints)的列表 | 必填 |  |
| `body_password` | 字符串 |  |  |
| `ca_file` | 字符串 |  |  |
| `call_timeout` | 时长 | `"10s"` |  |
| `dial_timeout` | 时长 | `"5s"` |  |
| `name` | 字符串 |  |  |
| `password` | 字符串 |  |  |
| `pin` | 字符串 |  |  |
| `ping_interval` | 时长 | `"5s"` |  |
| `ping_timeout` | 时长 | `"5s"` |  |
| `pool_size` | 整数，0 到 100 | `10` |  |
| `quic_insecure` | 布尔值 |  |  |
| `quic_pin` | 字符串 |  | 已弃用。 |
| `retry_interval` | 时长 | `"3s"` |  |
| `token` | 字符串 |  | **akit：**akit 的 token 形如 `akitt1.<id>.<secret>`（决定 037）；fit 签发的 token（`fitt1.`）写成 akit 的前缀，其 ID 和 secret 不变（决定 038）。 |
<!-- END GENERATED -->

### `tunnel.node.hubs[].endpoints[]`

<!-- BEGIN GENERATED: tunnel.node.hubs[].endpoints[] -->
<a id="cfg-tunnel-node-hubs-endpoints"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-node-hubs-endpoints)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | 必填 |  |
| `disabled` | 布尔值 |  |  |
| `links` | 整数，0 到 100 |  |  |
<!-- END GENERATED -->

### `tunnel.node.services[]`

<!-- BEGIN GENERATED: tunnel.node.services[] -->
<a id="cfg-tunnel-node-services"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-node-services)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | 必填 |  |
| `name` | 字符串 | 必填 |  |
| `description` | 字符串 |  |  |
<!-- END GENERATED -->

### `tunnel.node.console`

<!-- BEGIN GENERATED: tunnel.node.console -->
<a id="cfg-tunnel-node-console"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-node-console)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | 必填 |  |
| `users` | [对象](#cfg-tunnel-node-console-users)的列表 | 必填 |  |
| `access` | [对象](#cfg-tunnel-node-console-access) |  |  |
| `cert_file` | 字符串 |  |  |
| `key_file` | 字符串 |  |  |
| `max_conns` | 整数，≥ 0 | `32` |  |
| `max_sessions` | 整数，≥ 0 | `64` |  |
| `mptcp` | 布尔值 |  | **尚不支持**（not supported yet）：按名称拒绝。 |
| `session_lifetime` | 时长 | `"12h"` |  |
| `session_timeout` | 时长 | `"30m"` |  |
<!-- END GENERATED -->

### `tunnel.node.console.users[]`

<!-- BEGIN GENERATED: tunnel.node.console.users[] -->
<a id="cfg-tunnel-node-console-users"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-node-console-users)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `password_hash` | 字符串 | 必填 |  |
| `username` | 字符串 | 必填 |  |
<!-- END GENERATED -->

### `tunnel.node.console.access`

<!-- BEGIN GENERATED: tunnel.node.console.access -->
<a id="cfg-tunnel-node-console-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-node-console-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `tunnel.proxy`

<!-- BEGIN GENERATED: tunnel.proxy -->
<a id="cfg-tunnel-proxy"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-proxy)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `access` | [对象](#cfg-tunnel-proxy-access) |  |  |
| `console` | [对象](#cfg-tunnel-proxy-console) |  | **akit：**在 I109 提供角色页面之前 `akit run` 拒绝它；`akit validate` 会检查它。 |
| `forwards` | [对象](#cfg-tunnel-proxy-forwards)的列表 |  |  |
| `hubs` | [对象](#cfg-tunnel-proxy-hubs)的列表 |  |  |
| `idle_timeout` | 时长 | `"2h"` |  |
| `max_tunnels` | 整数，≥ 0 | `4096` |  |
| `meta` | 值为字符串的映射 |  |  |
| `name` | 字符串 |  |  |
| `open_timeout` | 时长 | `"20s"` |  |
| `web_proxies` | [对象](#cfg-tunnel-proxy-web-proxies)的列表 |  | **akit：**由 `akit run` 运行（I103b），密封方式同 fit：既可提供 fit 的 hub 的控制台，也可提供 akit 的。其 WebSocket 发送 `User-Agent: akit`。 |
<!-- END GENERATED -->

### `tunnel.proxy.hubs[]`

<!-- BEGIN GENERATED: tunnel.proxy.hubs[] -->
<a id="cfg-tunnel-proxy-hubs"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-proxy-hubs)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `endpoints` | [对象](#cfg-tunnel-proxy-hubs-endpoints)的列表 | 必填 |  |
| `body_password` | 字符串 |  |  |
| `ca_file` | 字符串 |  |  |
| `call_timeout` | 时长 | `"10s"` |  |
| `dial_timeout` | 时长 | `"5s"` |  |
| `name` | 字符串 |  |  |
| `password` | 字符串 |  |  |
| `pin` | 字符串 |  |  |
| `ping_interval` | 时长 | `"5s"` |  |
| `ping_timeout` | 时长 | `"5s"` |  |
| `pool_size` | 整数，0 到 100 | `10` |  |
| `quic_insecure` | 布尔值 |  |  |
| `quic_pin` | 字符串 |  | 已弃用。 |
| `retry_interval` | 时长 | `"3s"` |  |
| `token` | 字符串 |  | **akit：**akit 的 token 形如 `akitt1.<id>.<secret>`（决定 037）；fit 签发的 token（`fitt1.`）写成 akit 的前缀，其 ID 和 secret 不变（决定 038）。 |
<!-- END GENERATED -->

### `tunnel.proxy.hubs[].endpoints[]`

<!-- BEGIN GENERATED: tunnel.proxy.hubs[].endpoints[] -->
<a id="cfg-tunnel-proxy-hubs-endpoints"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-proxy-hubs-endpoints)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | 必填 |  |
| `disabled` | 布尔值 |  |  |
| `links` | 整数，0 到 100 |  |  |
<!-- END GENERATED -->

### `tunnel.proxy.forwards[]`

<!-- BEGIN GENERATED: tunnel.proxy.forwards[] -->
<a id="cfg-tunnel-proxy-forwards"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-proxy-forwards)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `listen` | 字符串 | 必填 |  |
| `node` | 字符串 | 必填 |  |
| `service` | 字符串 | 必填 |  |
| `hub` | 字符串 |  |  |
<!-- END GENERATED -->

### `tunnel.proxy.web_proxies[]`

<!-- BEGIN GENERATED: tunnel.proxy.web_proxies[] -->
<a id="cfg-tunnel-proxy-web-proxies"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-proxy-web-proxies)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `listen` | 字符串 | 必填 |  |
| `password` | 字符串 | 必填 |  |
| `url` | 字符串 | 必填 |  |
| `max_conns` | 整数，≥ 0 | `32` |  |
| `name` | 字符串 |  |  |
<!-- END GENERATED -->

### `tunnel.proxy.access`

<!-- BEGIN GENERATED: tunnel.proxy.access -->
<a id="cfg-tunnel-proxy-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-proxy-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `tunnel.proxy.console`

<!-- BEGIN GENERATED: tunnel.proxy.console -->
<a id="cfg-tunnel-proxy-console"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-proxy-console)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | 必填 |  |
| `users` | [对象](#cfg-tunnel-proxy-console-users)的列表 | 必填 |  |
| `access` | [对象](#cfg-tunnel-proxy-console-access) |  |  |
| `cert_file` | 字符串 |  |  |
| `key_file` | 字符串 |  |  |
| `max_conns` | 整数，≥ 0 | `32` |  |
| `max_sessions` | 整数，≥ 0 | `64` |  |
| `mptcp` | 布尔值 |  | **尚不支持**（not supported yet）：按名称拒绝。 |
| `session_lifetime` | 时长 | `"12h"` |  |
| `session_timeout` | 时长 | `"30m"` |  |
<!-- END GENERATED -->

### `tunnel.proxy.console.users[]`

<!-- BEGIN GENERATED: tunnel.proxy.console.users[] -->
<a id="cfg-tunnel-proxy-console-users"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-proxy-console-users)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `password_hash` | 字符串 | 必填 |  |
| `username` | 字符串 | 必填 |  |
<!-- END GENERATED -->

### `tunnel.proxy.console.access`

<!-- BEGIN GENERATED: tunnel.proxy.console.access -->
<a id="cfg-tunnel-proxy-console-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-tunnel-proxy-console-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

## LLM

`llm` 包含 fit 的 LLM 角色（[fit 的指南](https://github.com/lesismal/fit/blob/main/docs/llm.zh-CN.md)），用于在多台机器
之间共享 AI 模型：node（`llm.node`）从本地或托管的上游提供 OpenAI、Anthropic、Gemini、Azure OpenAI、Ollama 和 Cohere
API 的模型；hub（`llm.hub`）是 node 和 proxy 汇合的地方；proxy（`llm.proxy`）向其本机或局域网中的 agent 提供模型的 API。
这些角色通过 WebSocket 组成的 mesh 互连，非回环地址上走 TLS（监听方的证书由 `pin` 固定或由 `ca_file` 检查），每条链路
用其监听方签发的 token（`akitt1.`，I99）或已弃用的角色密码证明。akit 像 fit 一样读取并检查这些角色（I98）；`akit run`
由 I104–I109 运行它们，在此之前拒绝设置了角色的配置。

```fit
llm {
	hub {
		listen { address :9210; self_signed true }
	}
}
```

### `llm`

<!-- BEGIN GENERATED: llm -->
<a id="cfg-llm"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `hub` | [对象](#cfg-llm-hub) |  |  |
| `node` | [对象](#cfg-llm-node) |  |  |
| `proxy` | [对象](#cfg-llm-proxy) |  |  |
<!-- END GENERATED -->

### `llm.hub`

<!-- BEGIN GENERATED: llm.hub -->
<a id="cfg-llm-hub"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-hub)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `access` | [对象](#cfg-llm-hub-access) |  |  |
| `console` | [对象](#cfg-llm-hub-console) |  |  |
| `id` | 字符串 |  |  |
| `limits` | [对象](#cfg-llm-hub-limits) |  |  |
| `listen` | [对象](#cfg-llm-hub-listen) |  |  |
| `max_nodes` | 整数，≥ 0 | `1024` |  |
| `name` | 字符串 |  |  |
| `peers` | [对象](#cfg-llm-hub-peers)的列表 |  |  |
| `tokens` | [对象](#cfg-llm-hub-tokens)的列表 |  |  |
<!-- END GENERATED -->

### `llm.hub.listen`

<!-- BEGIN GENERATED: llm.hub.listen -->
<a id="cfg-llm-hub-listen"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-hub-listen)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | 必填 |  |
| `cert` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `hub_password` | 字符串 |  |  |
| `key` | 字符串 |  |  |
| `key_file` | 字符串 |  |  |
| `node_password` | 字符串 |  |  |
| `password` | 字符串 |  |  |
| `proxy_password` | 字符串 |  |  |
| `self_signed` | 布尔值 |  |  |
<!-- END GENERATED -->

### `llm.hub.peers[]`

<!-- BEGIN GENERATED: llm.hub.peers[] -->
<a id="cfg-llm-hub-peers"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-hub-peers)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | 必填 |  |
| `role` | 字符串：`hub`、`node`、`proxy` | 必填 |  |
| `ca_file` | 字符串 |  |  |
| `password` | 字符串 |  |  |
| `pin` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `token` | 字符串 |  | **akit：**akit 的 token 形如 `akitt1.<id>.<secret>`（决定 037）；fit 签发的 token（`fitt1.`）写成 akit 的前缀，其 ID 和 secret 不变（决定 038）。 |
<!-- END GENERATED -->

### `llm.hub.limits`

<!-- BEGIN GENERATED: llm.hub.limits -->
<a id="cfg-llm-hub-limits"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-hub-limits)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `max_conns` | 整数，≥ 0 | `1024` |  |
| `max_inflight` | 整数，≥ 0 | `1024` |  |
| `ping_interval` | 时长 | `"15s"` |  |
| `retry_interval` | 时长 | `"5s"` |  |
| `slow_timeout` | 时长 | `"30s"` |  |
| `stream_idle` | 时长 | `"2m"` |  |
<!-- END GENERATED -->

### `llm.hub.tokens[]`

<!-- BEGIN GENERATED: llm.hub.tokens[] -->
<a id="cfg-llm-hub-tokens"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-hub-tokens)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `hash` | 字符串 | 必填 |  |
| `id` | 字符串 | 必填 |  |
| `name` | 字符串 | 必填 |  |
| `created_at` | 整数，≥ 0 |  |  |
| `expires_at` | 整数，≥ 0 |  |  |
| `members` | 字符串的列表 |  |  |
| `note` | 字符串 |  |  |
<!-- END GENERATED -->

### `llm.hub.access`

<!-- BEGIN GENERATED: llm.hub.access -->
<a id="cfg-llm-hub-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-hub-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `llm.hub.console`

<!-- BEGIN GENERATED: llm.hub.console -->
<a id="cfg-llm-hub-console"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-hub-console)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | 必填 |  |
| `users` | [对象](#cfg-llm-hub-console-users)的列表 | 必填 |  |
| `access` | [对象](#cfg-llm-hub-console-access) |  |  |
| `cert_file` | 字符串 |  |  |
| `key_file` | 字符串 |  |  |
| `max_conns` | 整数，≥ 0 | `32` |  |
| `max_sessions` | 整数，≥ 0 | `64` |  |
| `mptcp` | 布尔值 |  | **尚不支持**（not supported yet）：按名称拒绝。 |
| `session_lifetime` | 时长 | `"12h"` |  |
| `session_timeout` | 时长 | `"30m"` |  |
<!-- END GENERATED -->

### `llm.hub.console.users[]`

<!-- BEGIN GENERATED: llm.hub.console.users[] -->
<a id="cfg-llm-hub-console-users"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-hub-console-users)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `password_hash` | 字符串 | 必填 |  |
| `username` | 字符串 | 必填 |  |
<!-- END GENERATED -->

### `llm.hub.console.access`

<!-- BEGIN GENERATED: llm.hub.console.access -->
<a id="cfg-llm-hub-console-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-hub-console-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `llm.node`

<!-- BEGIN GENERATED: llm.node -->
<a id="cfg-llm-node"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-node)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `access` | [对象](#cfg-llm-node-access) |  |  |
| `console` | [对象](#cfg-llm-node-console) |  |  |
| `description` | 字符串 |  |  |
| `id` | 字符串 |  |  |
| `limits` | [对象](#cfg-llm-node-limits) |  |  |
| `listen` | [对象](#cfg-llm-node-listen) |  |  |
| `models` | [对象](#cfg-llm-node-models)的列表 |  |  |
| `name` | 字符串 |  |  |
| `peers` | [对象](#cfg-llm-node-peers)的列表 |  |  |
| `proxy` | [对象](#cfg-llm-node-proxy) |  |  |
| `settings` | [对象](#cfg-llm-node-settings) |  |  |
| `tokens` | [对象](#cfg-llm-node-tokens)的列表 |  |  |
<!-- END GENERATED -->

### `llm.node.listen`

<!-- BEGIN GENERATED: llm.node.listen -->
<a id="cfg-llm-node-listen"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-node-listen)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | 必填 |  |
| `cert` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `hub_password` | 字符串 |  |  |
| `key` | 字符串 |  |  |
| `key_file` | 字符串 |  |  |
| `node_password` | 字符串 |  |  |
| `password` | 字符串 |  |  |
| `proxy_password` | 字符串 |  |  |
| `self_signed` | 布尔值 |  |  |
<!-- END GENERATED -->

### `llm.node.peers[]`

<!-- BEGIN GENERATED: llm.node.peers[] -->
<a id="cfg-llm-node-peers"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-node-peers)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | 必填 |  |
| `role` | 字符串：`hub`、`node`、`proxy` | 必填 |  |
| `ca_file` | 字符串 |  |  |
| `password` | 字符串 |  |  |
| `pin` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `token` | 字符串 |  | **akit：**akit 的 token 形如 `akitt1.<id>.<secret>`（决定 037）；fit 签发的 token（`fitt1.`）写成 akit 的前缀，其 ID 和 secret 不变（决定 038）。 |
<!-- END GENERATED -->

### `llm.node.limits`

<!-- BEGIN GENERATED: llm.node.limits -->
<a id="cfg-llm-node-limits"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-node-limits)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `max_conns` | 整数，≥ 0 | `1024` |  |
| `max_inflight` | 整数，≥ 0 | `1024` |  |
| `ping_interval` | 时长 | `"15s"` |  |
| `retry_interval` | 时长 | `"5s"` |  |
| `slow_timeout` | 时长 | `"30s"` |  |
| `stream_idle` | 时长 | `"2m"` |  |
<!-- END GENERATED -->

### `llm.node.tokens[]`

<!-- BEGIN GENERATED: llm.node.tokens[] -->
<a id="cfg-llm-node-tokens"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-node-tokens)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `hash` | 字符串 | 必填 |  |
| `id` | 字符串 | 必填 |  |
| `name` | 字符串 | 必填 |  |
| `created_at` | 整数，≥ 0 |  |  |
| `expires_at` | 整数，≥ 0 |  |  |
| `members` | 字符串的列表 |  |  |
| `note` | 字符串 |  |  |
<!-- END GENERATED -->

### `llm.node.access`

<!-- BEGIN GENERATED: llm.node.access -->
<a id="cfg-llm-node-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-node-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `llm.node.console`

<!-- BEGIN GENERATED: llm.node.console -->
<a id="cfg-llm-node-console"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-node-console)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | 必填 |  |
| `users` | [对象](#cfg-llm-node-console-users)的列表 | 必填 |  |
| `access` | [对象](#cfg-llm-node-console-access) |  |  |
| `cert_file` | 字符串 |  |  |
| `key_file` | 字符串 |  |  |
| `max_conns` | 整数，≥ 0 | `32` |  |
| `max_sessions` | 整数，≥ 0 | `64` |  |
| `mptcp` | 布尔值 |  | **尚不支持**（not supported yet）：按名称拒绝。 |
| `session_lifetime` | 时长 | `"12h"` |  |
| `session_timeout` | 时长 | `"30m"` |  |
<!-- END GENERATED -->

### `llm.node.console.users[]`

<!-- BEGIN GENERATED: llm.node.console.users[] -->
<a id="cfg-llm-node-console-users"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-node-console-users)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `password_hash` | 字符串 | 必填 |  |
| `username` | 字符串 | 必填 |  |
<!-- END GENERATED -->

### `llm.node.console.access`

<!-- BEGIN GENERATED: llm.node.console.access -->
<a id="cfg-llm-node-console-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-node-console-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `llm.node.models[]`

<!-- BEGIN GENERATED: llm.node.models[] -->
<a id="cfg-llm-node-models"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-node-models)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `api` | 字符串：`openai`、`anthropic`、`gemini`、`azure_openai`、`ollama`、`cohere` | 必填 |  |
| `base_url` | 字符串 | 必填 |  |
| `name` | 字符串 | 必填 |  |
| `api_key` | 字符串 |  |  |
| `api_version` | 字符串 |  |  |
| `description` | 字符串 |  |  |
| `disabled` | 布尔值 |  |  |
| `max_inflight` | 整数，0 到 100000 |  |  |
| `upstream` | 字符串 |  |  |
<!-- END GENERATED -->

### `llm.node.settings`

<!-- BEGIN GENERATED: llm.node.settings -->
<a id="cfg-llm-node-settings"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-node-settings)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow_hub_manage` | 布尔值 |  |  |
| `gpu_data_dir` | 字符串 |  |  |
| `gpu_sudo` | 布尔值 | `true` |  |
| `job_timeout` | 时长 | `"1h"` |  |
| `refresh_interval` | 时长 | `"30s"` |  |
<!-- END GENERATED -->

### `llm.node.proxy`

<!-- BEGIN GENERATED: llm.node.proxy -->
<a id="cfg-llm-node-proxy"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-node-proxy)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `connect_timeout` | 时长 | `"10s"` |  |
| `first_byte_timeout` | 时长 | `"5m"` |  |
| `idle_timeout` | 时长 | `"5m"` |  |
| `max_body_bytes` | 整数，≥ 0 | `33554432` |  |
| `max_inflight` | 整数，≥ 0 | `256` |  |
| `timeout` | 时长 | `"30m"` |  |
<!-- END GENERATED -->

### `llm.proxy`

<!-- BEGIN GENERATED: llm.proxy -->
<a id="cfg-llm-proxy"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-proxy)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `access` | [对象](#cfg-llm-proxy-access) |  |  |
| `api` | [对象](#cfg-llm-proxy-api) |  |  |
| `api_keys` | [对象](#cfg-llm-proxy-api-keys)的列表 |  |  |
| `console` | [对象](#cfg-llm-proxy-console) |  |  |
| `id` | 字符串 |  |  |
| `limits` | [对象](#cfg-llm-proxy-limits) |  |  |
| `listen` | [对象](#cfg-llm-proxy-listen) |  |  |
| `name` | 字符串 |  |  |
| `peers` | [对象](#cfg-llm-proxy-peers)的列表 |  |  |
| `tokens` | [对象](#cfg-llm-proxy-tokens)的列表 |  |  |
<!-- END GENERATED -->

### `llm.proxy.listen`

<!-- BEGIN GENERATED: llm.proxy.listen -->
<a id="cfg-llm-proxy-listen"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-proxy-listen)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | 必填 |  |
| `cert` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `hub_password` | 字符串 |  |  |
| `key` | 字符串 |  |  |
| `key_file` | 字符串 |  |  |
| `node_password` | 字符串 |  |  |
| `password` | 字符串 |  |  |
| `proxy_password` | 字符串 |  |  |
| `self_signed` | 布尔值 |  |  |
<!-- END GENERATED -->

### `llm.proxy.peers[]`

<!-- BEGIN GENERATED: llm.proxy.peers[] -->
<a id="cfg-llm-proxy-peers"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-proxy-peers)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | 必填 |  |
| `role` | 字符串：`hub`、`node`、`proxy` | 必填 |  |
| `ca_file` | 字符串 |  |  |
| `password` | 字符串 |  |  |
| `pin` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `token` | 字符串 |  | **akit：**akit 的 token 形如 `akitt1.<id>.<secret>`（决定 037）；fit 签发的 token（`fitt1.`）写成 akit 的前缀，其 ID 和 secret 不变（决定 038）。 |
<!-- END GENERATED -->

### `llm.proxy.limits`

<!-- BEGIN GENERATED: llm.proxy.limits -->
<a id="cfg-llm-proxy-limits"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-proxy-limits)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `max_conns` | 整数，≥ 0 | `1024` |  |
| `max_inflight` | 整数，≥ 0 | `1024` |  |
| `ping_interval` | 时长 | `"15s"` |  |
| `retry_interval` | 时长 | `"5s"` |  |
| `slow_timeout` | 时长 | `"30s"` |  |
| `stream_idle` | 时长 | `"2m"` |  |
<!-- END GENERATED -->

### `llm.proxy.tokens[]`

<!-- BEGIN GENERATED: llm.proxy.tokens[] -->
<a id="cfg-llm-proxy-tokens"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-proxy-tokens)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `hash` | 字符串 | 必填 |  |
| `id` | 字符串 | 必填 |  |
| `name` | 字符串 | 必填 |  |
| `created_at` | 整数，≥ 0 |  |  |
| `expires_at` | 整数，≥ 0 |  |  |
| `members` | 字符串的列表 |  |  |
| `note` | 字符串 |  |  |
<!-- END GENERATED -->

### `llm.proxy.access`

<!-- BEGIN GENERATED: llm.proxy.access -->
<a id="cfg-llm-proxy-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-proxy-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `llm.proxy.console`

<!-- BEGIN GENERATED: llm.proxy.console -->
<a id="cfg-llm-proxy-console"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-proxy-console)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | 必填 |  |
| `users` | [对象](#cfg-llm-proxy-console-users)的列表 | 必填 |  |
| `access` | [对象](#cfg-llm-proxy-console-access) |  |  |
| `cert_file` | 字符串 |  |  |
| `key_file` | 字符串 |  |  |
| `max_conns` | 整数，≥ 0 | `32` |  |
| `max_sessions` | 整数，≥ 0 | `64` |  |
| `mptcp` | 布尔值 |  | **尚不支持**（not supported yet）：按名称拒绝。 |
| `session_lifetime` | 时长 | `"12h"` |  |
| `session_timeout` | 时长 | `"30m"` |  |
<!-- END GENERATED -->

### `llm.proxy.console.users[]`

<!-- BEGIN GENERATED: llm.proxy.console.users[] -->
<a id="cfg-llm-proxy-console-users"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-proxy-console-users)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `password_hash` | 字符串 | 必填 |  |
| `username` | 字符串 | 必填 |  |
<!-- END GENERATED -->

### `llm.proxy.console.access`

<!-- BEGIN GENERATED: llm.proxy.console.access -->
<a id="cfg-llm-proxy-console-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-proxy-console-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `llm.proxy.api`

<!-- BEGIN GENERATED: llm.proxy.api -->
<a id="cfg-llm-proxy-api"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-proxy-api)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | 必填 |  |
| `cert_file` | 字符串 |  |  |
| `first_byte_timeout` | 时长 | `"5m"` |  |
| `key_file` | 字符串 |  |  |
| `max_body_bytes` | 整数，≥ 0 | `33554432` |  |
| `max_conns` | 整数，≥ 0 | `256` |  |
| `max_inflight` | 整数，≥ 0 | `256` |  |
| `timeout` | 时长 | `"30m"` |  |
<!-- END GENERATED -->

### `llm.proxy.api_keys[]`

<!-- BEGIN GENERATED: llm.proxy.api_keys[] -->
<a id="cfg-llm-proxy-api-keys"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-llm-proxy-api-keys)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `hash` | 字符串 | 必填 |  |
| `id` | 字符串 | 必填 |  |
| `name` | 字符串 | 必填 |  |
| `created_at` | 整数，≥ 0 |  |  |
| `prefix` | 字符串 |  |  |
<!-- END GENERATED -->

## WebRTC

`webrtc` 包含 fit 的 WebRTC 角色（[fit 的指南](https://github.com/lesismal/fit/blob/main/docs/webrtc.zh-CN.md)）：
供无法直接互通的 peer 使用的 TURN 服务器（`webrtc.turn`，RFC 8656）；[`whip`](#whip) 和 [`whep`](#whep) 处理器的媒体
服务器（`webrtc.media`），所有 PeerConnection 共享一个 UDP 端口；以及 [`webrtc_proxy`](#webrtc_proxy) 处理器的中继
（`webrtc.proxy`），akit 后面的媒体服务器的 peer 经由这一个 UDP 端口到达它们。akit 像 fit 一样读取并检查它们（I110，
[决定 039](../decisions/039-webrtc.zh-CN.md)）；`akit run` 基于 akio-turn 运行 TURN 服务器（I111、I112），基于 akio-webrtc
运行 `whip` 和 `whep` 的媒体服务器（I113），并运行 `webrtc_proxy` 的中继（I114）。处理器的 `auth`（一个 `media_auth` 策略）由 akit-media 的守卫检查（I126）。

```fit
webrtc {
	turn {
		listen :3478
		realm example.com
		users alice { password a-password }
		relay_ip 10.0.0.5
	}
}
```

### `webrtc`

<!-- BEGIN GENERATED: webrtc -->
<a id="cfg-webrtc"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-webrtc)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `media` | [对象](#cfg-webrtc-media) |  | **akit：**akio-webrtc 的 ICE lite `RtcServer`（I113）：以发布者各类媒体中第一个列于 `codecs` 的编解码器应答，其 RTP 到达时即转发给每个观看者（`Peer::write_rtp`），`max_bitrate` 以 REMB 告知并以两秒突发量强制执行，`ice_timeout` 作为 peer 的 consent 超时。`listen` 端口为 0 时，服务器启动时先找一个空闲端口，因为应答要写出它。`/metrics` 有 fit 的媒体指标族，名为 `akit_webrtc_media_*`。 |
| `proxy` | [对象](#cfg-webrtc-proxy) |  | **akit：**引擎上的一个 UDP 监听器（I114）：新 peer 地址的首个数据报必须是已应答会话的 ufrag 的 STUN Binding 请求，并由其 pwd 签名；其中继是引擎上一个自己的 UDP 套接字（`relay_ip`、范围内的端口，跳过已占用的），peer 在 `idle_timeout` 内没有数据报时关闭（akio 对其连接的空闲超时）。`/metrics` 有 fit 的代理指标族，名为 `akit_webrtc_proxy_*`。 |
| `turn` | [对象](#cfg-webrtc-turn) |  | **akit：**akio-turn 的服务器（I111、I112）：`SOFTWARE` 为 `akit`；TCP allocation（RFC 6062）以 442 拒绝，同 fit。用户、secret、peer 规则、access、证书、带宽、配额、上限和生存期就地修改；地址、realm、中继地址、端口范围、nonce secret、流的上限或 `mptcp` 的变化启动新服务器，被替换的服务器排空（新 allocation 以 508 拒绝）`-shutdown-timeout`。`/metrics` 有 fit 的 TURN 指标族，名为 `akit_turn_*`。 |
<!-- END GENERATED -->

### `webrtc.turn`

<!-- BEGIN GENERATED: webrtc.turn -->
<a id="cfg-webrtc-turn"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-webrtc-turn)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `listen` | 字符串的列表 | 必填 |  |
| `realm` | 字符串 | 必填 |  |
| `relay_ip` | 字符串 | 必填 |  |
| `access` | [对象](#cfg-webrtc-turn-access) |  |  |
| `allowed_peers` | 字符串的列表 |  |  |
| `default_lifetime` | 时长 | `"10m"` |  |
| `denied_peers` | 字符串的列表 |  |  |
| `listen_tcp` | 字符串的列表 |  |  |
| `listen_tls` | 字符串的列表 |  |  |
| `max_allocations` | 整数，≥ 0 | `1024` |  |
| `max_allocations_per_user` | 整数，≥ 0 | `16` |  |
| `max_channels` | 整数，≥ 0 | `64` |  |
| `max_lifetime` | 时长 | `"1h"` |  |
| `max_permissions` | 整数，≥ 0 | `64` |  |
| `max_stream_message` | 整数，≥ 0 | `8192` |  |
| `mptcp` | 布尔值 |  | **akit：**`listen_tcp` 和 `listen_tls` 使用普通 TCP，如同 fit 在不支持多路径 TCP 的内核上；服务器启动时会说明。 |
| `nonce_lifetime` | 时长 | `"10m"` |  |
| `nonce_secret` | 字符串 |  |  |
| `port_max` | 整数，0 到 65535 |  |  |
| `port_min` | 整数，0 到 65535 |  |  |
| `public_ip` | 字符串 |  |  |
| `secret` | 字符串 |  |  |
| `stream_idle_timeout` | 时长 | `"30s"` |  |
| `tls` | [对象](#cfg-webrtc-turn-tls) |  |  |
| `user_bandwidth` | 整数，≥ 0 | `2097152` |  |
| `users` | [对象](#cfg-webrtc-turn-users)的列表 |  |  |
<!-- END GENERATED -->

### `webrtc.turn.tls`

<!-- BEGIN GENERATED: webrtc.turn.tls -->
<a id="cfg-webrtc-turn-tls"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-webrtc-turn-tls)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `certificates` | [对象](#cfg-webrtc-turn-tls-certificates)的列表 | 必填 |  |
<!-- END GENERATED -->

### `webrtc.turn.tls.certificates[]`

<!-- BEGIN GENERATED: webrtc.turn.tls.certificates[] -->
<a id="cfg-webrtc-turn-tls-certificates"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-webrtc-turn-tls-certificates)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `cert_file` | 字符串 | 必填 |  |
| `key_file` | 字符串 | 必填 |  |
| `disabled` | 布尔值 |  |  |
<!-- END GENERATED -->

### `webrtc.turn.users[]`

<!-- BEGIN GENERATED: webrtc.turn.users[] -->
<a id="cfg-webrtc-turn-users"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-webrtc-turn-users)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `name` | 字符串 | 必填 |  |
| `key` | 字符串 |  |  |
| `password` | 字符串 |  |  |
<!-- END GENERATED -->

### `webrtc.turn.access`

<!-- BEGIN GENERATED: webrtc.turn.access -->
<a id="cfg-webrtc-turn-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-webrtc-turn-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `webrtc.media`

<!-- BEGIN GENERATED: webrtc.media -->
<a id="cfg-webrtc-media"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-webrtc-media)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `listen` | 字符串 | 必填 |  |
| `access` | [对象](#cfg-webrtc-media-access) |  |  |
| `codecs` | 字符串的列表 | `["opus", "VP8", "VP9", "H264", "AV1"]` |  |
| `connect_timeout` | 时长 | `"30s"` |  |
| `ice_servers` | [对象](#cfg-webrtc-media-ice-servers)的列表 |  |  |
| `ice_timeout` | 时长 | `"30s"` |  |
| `key_frame_interval` | 时长 | `"500ms"` |  |
| `max_bitrate` | 整数，≥ 0 | `8000000` |  |
| `max_peer_connections` | 整数，≥ 0 | `1024` |  |
| `max_sdp_bytes` | 整数，≥ 0 | `32768` |  |
| `max_streams` | 整数，≥ 0 | `64` |  |
| `max_viewers` | 整数，≥ 0 | `256` |  |
| `public_ips` | 字符串的列表 |  |  |
| `turn_credential_ttl` | 时长 | `"1h"` |  |
| `turn_urls` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `webrtc.media.access`

<!-- BEGIN GENERATED: webrtc.media.access -->
<a id="cfg-webrtc-media-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-webrtc-media-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `webrtc.media.ice_servers[]`

<!-- BEGIN GENERATED: webrtc.media.ice_servers[] -->
<a id="cfg-webrtc-media-ice-servers"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-webrtc-media-ice-servers)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `urls` | 字符串的列表 | 必填 |  |
| `credential` | 字符串 |  |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `webrtc.proxy`

<!-- BEGIN GENERATED: webrtc.proxy -->
<a id="cfg-webrtc-proxy"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-webrtc-proxy)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `listen` | 字符串 | 必填 |  |
| `access` | [对象](#cfg-webrtc-proxy-access) |  |  |
| `idle_timeout` | 时长 | `"30s"` |  |
| `max_relays` | 整数，≥ 0 | `4096` |  |
| `max_sessions` | 整数，≥ 0 | `4096` |  |
| `port_max` | 整数，0 到 65535 |  |  |
| `port_min` | 整数，0 到 65535 |  |  |
| `public_ips` | 字符串的列表 |  |  |
| `relay_ip` | 字符串 |  |  |
| `session_timeout` | 时长 | `"30s"` |  |
<!-- END GENERATED -->

### `webrtc.proxy.access`

<!-- BEGIN GENERATED: webrtc.proxy.access -->
<a id="cfg-webrtc-proxy-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-webrtc-proxy-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

## 媒体鉴权

`media_auth` 列出 fit 的具名策略，规定谁可以推送和播放哪些流（[fit 的指南](https://github.com/lesismal/fit/blob/main/docs/streaming.zh-CN.md#auth)）：
静态 token（或其 SHA-256）、带密码或 bcrypt 哈希的用户、为 `akit media-token` 签发的 token 签名的密钥，以及任何人都可执行
的动作。流媒体角色的监听器和媒体处理器用 `auth` 指定一个策略，按流的路径检查。akit 像 fit 一样读取并检查这些策略（I120），
`akit run` 应用它们（I121）。策略的 `keys` 自 I143 随 `media_tokens` 读取，其 `url_signing` 自 I144 读取。

```fit
media_auth live {
	public play
	tokens studio {
		token_sha256 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08
		publish live/*
	}
}
```

### `media_auth[]`

<!-- BEGIN GENERATED: media_auth[] -->
<a id="cfg-media-auth"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-media-auth)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `name` | 字符串 | 必填 |  |
| `keys` | [对象](#cfg-media-auth-keys)的列表 |  |  |
| `public` | 字符串：`publish`、`play`的列表 |  |  |
| `secret` | 字符串 |  |  |
| `secret_file` | 字符串 |  |  |
| `token_ttl` | 时长 | `"12h"` |  |
| `tokens` | [对象](#cfg-media-auth-tokens)的列表 |  |  |
| `url_signing` | [对象](#cfg-media-auth-url-signing) |  | **akit：**在 I/O 线程上检查，没有回调（I144）：MAC、过期时间、地址、`Referer` 和 `Origin`，然后是会话在策略自己的表中的条目，跨重载保留。同一密钥、密钥环和策略名下，fit 签发的 URL 能在 akit 上播放，akit 签发的也能在 fit 上播放（决定 043）。拒绝为 403 `the playback URL is refused: <reason>`，超过 `max_tracked_sessions` 的新会话为 503。 |
| `users` | [对象](#cfg-media-auth-users)的列表 |  |  |
<!-- END GENERATED -->

### `media_auth[].tokens[]`

<!-- BEGIN GENERATED: media_auth[].tokens[] -->
<a id="cfg-media-auth-tokens"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-media-auth-tokens)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `name` | 字符串 |  |  |
| `play` | 字符串的列表 |  |  |
| `publish` | 字符串的列表 |  |  |
| `token` | 字符串 |  |  |
| `token_sha256` | 字符串 |  |  |
<!-- END GENERATED -->

### `media_auth[].users[]`

<!-- BEGIN GENERATED: media_auth[].users[] -->
<a id="cfg-media-auth-users"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-media-auth-users)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `name` | 字符串 | 必填 |  |
| `password` | 字符串 |  |  |
| `password_hash` | 字符串 |  |  |
| `play` | 字符串的列表 |  |  |
| `publish` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `media_auth[].keys[]`

<!-- BEGIN GENERATED: media_auth[].keys[] -->
<a id="cfg-media-auth-keys"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-media-auth-keys)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `key` | 字符串 | 必填 |  |
| `secret` | 字符串 |  |  |
| `secret_file` | 字符串 |  |  |
<!-- END GENERATED -->

### `media_auth[].url_signing`

会过期的播放 URL（I144）：站点的后端，或 `media_tokens` 的 `POST <prefix>/urls`，为一位观众和一个资源签发
URL，资源是 `vod` 某个条目或 `hls`、`httpflv` 某路流的路径前缀；用它取得的播放列表给其中列出的每个 URI 一个自己的授权，
放在 URI 的查询里，或放在 cookie `akit_media_grant` 里。URL 与 fit 的逐字节相同（决定 043）：同一密钥、同一策略名下，
fit 签发的 URL 能在 akit 上播放，反之亦然。

<!-- BEGIN GENERATED: media_auth[].url_signing -->
<a id="cfg-media-auth-url-signing"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-media-auth-url-signing)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `bind_address` | 字符串：`ip`、`subnet` | `"ip"` |  |
| `cookie` | 布尔值 |  | **akit：**cookie 为 `akit_media_grant`（fit 的 `fit_media_grant`，决定 037）；URL 和授权本身与 fit 的逐字节相同（决定 043）。 |
| `max_sessions` | 整数，≥ 0 |  |  |
| `max_tracked_sessions` | 整数，≥ 0 | `100000` |  |
| `on_limit` | 字符串：`refuse`、`end_oldest` | `"refuse"` |  |
| `origins` | 字符串的列表 |  |  |
| `play_grace` | 时长 | `"30m"` |  |
| `referers` | 字符串的列表 |  |  |
| `session_idle` | 时长 | `"2m"` |  |
| `trusted_proxies` | 字符串的列表 |  |  |
| `ttl` | 时长 | `"10m"` |  |
<!-- END GENERATED -->

## 流媒体

`streaming` 是 fit 的流媒体角色（[fit 的指南](https://github.com/lesismal/fit/blob/main/docs/streaming.zh-CN.md)）：
一个基于 akio-media 的媒体中心，一路流按其路径通过 RTMP、RTSP、SRT 或 WHIP 推送一次，即可通过其中任一协议以及 HTTP-FLV、
HLS 和 WHEP 播放。akit 像 fit 一样读取并检查该角色（I120），`akit run` 运行它（I122；其 `webrtc` 端口从 I124 起；其 `channels` 从 I145 起，其 `push` 从 I146 起）。尚不读取：
Multipath TCP。

```fit
media_auth live { public play; tokens studio { token 0123456789abcdef-studio; publish live/* } }

streaming {
	rtmp { listen :1935; auth live }
	srt { listen :8890; auth live }
}
```

### `streaming`

<!-- BEGIN GENERATED: streaming -->
<a id="cfg-streaming"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-streaming)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `access` | [对象](#cfg-streaming-access) |  |  |
| `channels` | [对象](#cfg-streaming-channels)的列表 |  |  |
| `gop_cache_bytes` | 整数，≥ 0 | `8388608` |  |
| `max_players` | 整数，≥ 0 | `256` |  |
| `max_streams` | 整数，≥ 0 | `64` |  |
| `push` | [对象](#cfg-streaming-push)的列表 |  |  |
| `rtmp` | [对象](#cfg-streaming-rtmp) |  |  |
| `rtsp` | [对象](#cfg-streaming-rtsp) |  |  |
| `srt` | [对象](#cfg-streaming-srt) |  |  |
| `webrtc` | [对象](#cfg-streaming-webrtc) |  |  |
<!-- END GENERATED -->

### `streaming.rtmp`

<!-- BEGIN GENERATED: streaming.rtmp -->
<a id="cfg-streaming-rtmp"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-streaming-rtmp)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `listen` | 字符串 | 必填 |  |
| `auth` | 字符串 |  | **akit：**拒绝时以 fit 的状态应答：推流为 `NetStream.Publish.Unauthorized`（密码仍在检查时其描述会说明：再试一次），播放为 `NetStream.Play.Failed`，且没有 `Play.Start`（akio A263）。 |
| `handshake_timeout` | 时长 | `"10s"` | **akit：**同时约束 RTMP 握手（C0 到 C2）和到第一次被接受的推流或播放的时间（akio-media 的 `start_timeout`，akio A263）。 |
| `idle_timeout` | 时长 | `"30s"` |  |
| `max_conns` | 整数，≥ 0 | `1024` |  |
| `max_message_bytes` | 整数，≥ 0 | `8388608` |  |
| `mptcp` | 布尔值 |  | **尚不支持**（not supported yet）：按名称拒绝。 |
| `play_wait` | 时长 |  |  |
<!-- END GENERATED -->

### `streaming.rtsp`

<!-- BEGIN GENERATED: streaming.rtsp -->
<a id="cfg-streaming-rtsp"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-streaming-rtsp)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `listen` | 字符串 | 必填 |  |
| `auth` | 字符串 |  | **akit：**每个请求在 akio-media 的请求钩子中检查，与 fit 相同（akio A264）：凭据为 `auth_methods` 提供的 Digest 或 Basic，或 URL 的查询参数（轨道控制可像 ffmpeg 那样写在其后）；拒绝时答复带质询的 401、403，或在检查密码哈希期间答复 503。 |
| `auth_methods` | 字符串：`digest`、`basic`的列表 |  |  |
| `idle_timeout` | 时长 | `"60s"` |  |
| `max_conns` | 整数，≥ 0 | `1024` |  |
| `mptcp` | 布尔值 |  | **尚不支持**（not supported yet）：按名称拒绝。 |
| `play_wait` | 时长 |  |  |
| `realm` | 字符串 | `"fit"` |  |
| `session_timeout` | 时长 | `"60s"` |  |
<!-- END GENERATED -->

### `streaming.srt`

<!-- BEGIN GENERATED: streaming.srt -->
<a id="cfg-streaming-srt"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-streaming-srt)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `listen` | 字符串 | 必填 |  |
| `auth` | 字符串 |  | **akit：**在 akio A265 之前，放在访问控制语法资源中的 token（`#!::r=live/cam?token=T,m=publish`）以 1400 拒绝：请放在 `s=` 中，或放在普通 stream ID 的查询参数中（`live/cam?token=T`）。 |
| `latency` | 时长 | `"120ms"` |  |
| `max_conns` | 整数，≥ 0 | `1024` |  |
| `passphrase` | 字符串 |  |  |
| `peer_idle_timeout` | 时长 | `"5s"` |  |
| `play_wait` | 时长 |  |  |
<!-- END GENERATED -->

### `streaming.webrtc`

<!-- BEGIN GENERATED: streaming.webrtc -->
<a id="cfg-streaming-webrtc"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-streaming-webrtc)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `listen` | 字符串 | 必填 | **akit：**端口为 0 时，在监听器绑定前先选好端口，因为答复中必须写明它（akio A268）。 |
| `connect_timeout` | 时长 | `"15s"` |  |
| `ice_servers` | [对象](#cfg-streaming-webrtc-ice-servers)的列表 |  |  |
| `max_offer_bytes` | 整数，0 到 65536 | `32768` |  |
| `max_sessions` | 整数，≥ 0 | `256` |  |
| `play_wait` | 时长 |  | **akit：**在 akio A267 之前不起作用：对没有推流者的流的 WHEP offer 立即以 404 答复，设置它时 `akit run` 记录一条警告。推流者离开时 WHEP 观众立即结束，而 fit 的会等下一个推流者 10 秒。 |
| `public_ips` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `streaming.webrtc.ice_servers[]`

<!-- BEGIN GENERATED: streaming.webrtc.ice_servers[] -->
<a id="cfg-streaming-webrtc-ice-servers"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-streaming-webrtc-ice-servers)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `urls` | 字符串的列表 | 必填 |  |
| `credential` | 字符串 |  |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `streaming.access`

<!-- BEGIN GENERATED: streaming.access -->
<a id="cfg-streaming-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-streaming-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `streaming.channels[]`

频道（I145）：把媒体库的条目作为直播流播放到媒体中心，按顺序、随机、循环或按某个时区的节目表播放，按其时间戳控制节奏，时间戳从一个条目
延续到下一个；每种出口都在其 auth 下播放它们。重载就地修改频道，从其下一个条目生效；Admin API 在 `/streaming/channels` 列出它们，
并启动、停止和跳过它们。设置了 `encrypt`（I147）的频道以 HLS 播放，密钥按 fit 的方式从其媒体库的 secret 派生，只由设置了 `auth`
的 `hls` 处理器提供；重载改变其加密时，其 HLS 在新的加密下重新开始。

```fit
media_library films { roots /srv/films }

streaming {
	rtmp { listen :1935 }
	channels tv/films {
		library films
		items films/bbb sintel
		schedule { at "mon-fri 20:00"; item sintel }
		time_zone Asia/Shanghai
	}
}
```

<!-- BEGIN GENERATED: streaming.channels[] -->
<a id="cfg-streaming-channels"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-streaming-channels)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `library` | 字符串 | 必填 |  |
| `name` | 字符串 | 必填 | **akit：**由 `akit run` 运行（I145）：每个频道在 akio 的计时线程上控制节奏（`akio::timer::after_send`，A296），其样本在其媒体库的文件池上读取。`/metrics` 有 fit 的频道指标族，名为 `akit_streaming_channel*`；Admin API 提供 `/streaming/channels`。 |
| `encrypt` | 布尔值 |  | **akit：**由 `akit run` 运行（I147）：akio-media 的 HLS 复用器加密频道的分片和部分分片，每 `key_rotation` 个分片换一把密钥，每把密钥按 fit 的方式从媒体库的 secret 派生，派生自 `<stream>/<session>` 及其编号，重新启动的复用器有自己的会话。其密钥在分片旁命名为 `key-<n>.key`（MPEG-TS 为 `key-<n>.key?format=ts`），而 fit 命名为 `key-<session>-<n>.key`：两种方式下播放器都按播放列表取用（决定 043）。 |
| `items` | 字符串的列表 |  |  |
| `key_rotation` | 整数，0 到 100000 | `10` |  |
| `loop` | 布尔值 | `true` |  |
| `max_buffer_bytes` | 整数，≥ 0 | `16777216` |  |
| `order` | 字符串：`sequence`、`shuffle` | `"sequence"` |  |
| `push` | [对象](#cfg-streaming-channels-push)的列表 |  |  |
| `read_ahead` | 时长 | `"3s"` |  |
| `rendition` | 字符串 |  |  |
| `schedule` | [对象](#cfg-streaming-channels-schedule)的列表 |  |  |
| `time_zone` | 字符串 | `"UTC"` | **akit：**读取配置时检查其形式；时区本身在角色应用配置时从系统的 zoneinfo 文件加载，角色会报告它不认识的时区（决定 043）。 |
<!-- END GENERATED -->

### `streaming.channels[].schedule[]`

<!-- BEGIN GENERATED: streaming.channels[].schedule[] -->
<a id="cfg-streaming-channels-schedule"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-streaming-channels-schedule)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `at` | 字符串 | 必填 |  |
| `item` | 字符串 | 必填 |  |
<!-- END GENERATED -->

## 媒体库

`
### `streaming.channels[].push[]`

频道的推送目标（I146），同 `streaming.push` 的，其流为该频道。

<!-- BEGIN GENERATED: streaming.channels[].push[] -->
<a id="cfg-streaming-channels-push"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-streaming-channels-push)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `url` | 字符串 | 必填 | **akit：**`rtmps://` 通过 TLS 进行，URL 未给端口时为 443，服务器证书用系统根证书检查（akio A297）。RTMP 推流在其客户端结束时（包括因凭据被拒）按自己的退避重试，`retry_min` 倍增至 `retry_max`，与 fit 相同；其客户端告知每个状态和字节数（A298）。 |
| `connect_timeout` | 时长 | `"10s"` |  |
| `name` | 字符串 |  |  |
| `retry_max` | 时长 | `"30s"` |  |
| `retry_min` | 时长 | `"1s"` |  |
| `stream` | 字符串 |  |  |
<!-- END GENERATED -->

### `streaming.push[]`

推送目标（I146）：把媒体中心的流转推到外部的 RTMP 或 SRT 服务器（如 CDN 的接入点），断开时按退避重新连接；其状态在 Admin API 的
`/streaming/push`。SRT 目标在角色的引擎上拨号，其流封装为 MPEG-TS；RTMP 目标是 akio-media 的 RTMP 推流，它把进入的每个状态
和字节数告诉推送，推送按自己的退避重试（akio API 请求 A298）。`rtmps://` 通过 TLS 进行，URL 未给端口时为 443（A297）。

```fit
streaming {
	rtmp { listen :1935 }
	push { stream live/cam; url rtmp://ingest.example.com/live/stream-key; retry_max 1m }
}
```

<!-- BEGIN GENERATED: streaming.push[] -->
<a id="cfg-streaming-push"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-streaming-push)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `url` | 字符串 | 必填 | **akit：**`rtmps://` 通过 TLS 进行，URL 未给端口时为 443，服务器证书用系统根证书检查（akio A297）。RTMP 推流在其客户端结束时（包括因凭据被拒）按自己的退避重试，`retry_min` 倍增至 `retry_max`，与 fit 相同；其客户端告知每个状态和字节数（A298）。 |
| `connect_timeout` | 时长 | `"10s"` |  |
| `name` | 字符串 |  |  |
| `retry_max` | 时长 | `"30s"` |  |
| `retry_min` | 时长 | `"1s"` |  |
| `stream` | 字符串 |  |  |
<!-- END GENERATED -->
media_library` 列出 fit 的命名媒体库（[fit 的指南](https://github.com/lesismal/fit/blob/main/docs/media-library.zh-CN.md)）：
扫描成条目目录的若干 MP4 文件（`.mp4`、`.m4v`、`.m4a`、`.mov`）所在目录，每个条目是一个标题及其版本、音频、字幕和海报，由
`vod` 点播、由频道直播。akit 按 fit 的方式读取并检查媒体库（I140），并用 akio-media 的 MP4 读取器读取文件；`akit run` 扫描
它们（I141），Admin API 在 `/media/library` 列出它们；设置 `upload_dir` 后，可以从控制台或 Admin API 向媒体库上传文件，可续传，
与 fit 相同（I149）。

```fit
media_library films {
	roots /srv/media/films /srv/media/shows
	exclude **/extras/**
	scan_interval 30m
}
```

### `media_library[]`

<!-- BEGIN GENERATED: media_library[] -->
<a id="cfg-media-library"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-media-library)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `name` | 字符串 | 必填 |  |
| `roots` | 字符串的列表 | 必填 |  |
| `exclude` | 字符串的列表 |  |  |
| `file_queue` | 整数，≥ 0 | `4096` |  |
| `file_timeout` | 时长 | `"10s"` |  |
| `file_workers` | 整数，≥ 0 |  | **akit：**文件池的线程随工作到来而启动，至多这么多个，并在媒体库运行期间保留。 |
| `files` | 字符串的列表 |  |  |
| `follow_symlinks` | 布尔值 |  |  |
| `max_catalog_bytes` | 整数，≥ 0 | `67108864` |  |
| `max_files` | 整数，≥ 0 | `200000` |  |
| `max_items` | 整数，≥ 0 | `20000` |  |
| `max_probes` | 整数，≥ 0 | `4` | **akit：**akit 在扫描自己的线程上探测，同时至多这么多个，而不是在文件池上，文件池留给正在提供的文件（决定 043）；探测读取 `moov` 中除样本表以外的各个 box，每个文件若干 KB（akio A295）。 |
| `max_sidecar_bytes` | 整数，0 到 1048576 | `65536` |  |
| `max_subtitle_bytes` | 整数，≥ 0 | `2097152` |  |
| `max_table_bytes` | 整数，≥ 0 | `134217728` | **akit：**akit 整个保留文件解析后的 `moov`（akio-media 的 `Movie`，含每条轨道的样本索引），而不是每条轨道一个表，上限相同（决定 043）。 |
| `max_upload_bytes` | 整数，≥ 0 | `34359738368` |  |
| `max_uploads` | 整数，0 到 1024 | `4` |  |
| `min_free_bytes` | 整数，≥ 0 | `1073741824` |  |
| `scan_interval` | 时长 | `"10m"` |  |
| `secret` | 字符串 |  |  |
| `secret_file` | 字符串 |  |  |
| `upload_dir` | 字符串 |  | **akit：**从 I149 起读取：临时文件是 akit 的 `.akit-upload-<id>.part` 和 `.json`（决定 037）；fit 的 `.fit-upload-*` 文件不会被接管，也不会被改动。 |
| `upload_expiry` | 时长 | `"24h"` |  |
<!-- END GENERATED -->

## BitTorrent

`bittorrent` 包含 fit 的 BitTorrent 角色（[fit 的指南](https://github.com/lesismal/fit/blob/main/docs/bittorrent.md)）：
客户端（`bittorrent.client`）在同一个端口上以 TCP 和 UDP（uTP、DHT 和 UDP tracker）下载和做种，
其种子保存在 `data_dir` 中跨重启保留；tracker（`bittorrent.tracker`）应答 announce 和 scrape，
HTTP 经由处理器为 `bt_tracker` 的路由，UDP 在其自己的 `listen` 上。akit 像 fit 一样读取并检查这些
角色（I150）；`akit run` 从 I151 起运行 tracker，从 I152 起运行客户端，从 I153 起支持分类、
`watch_dir`、.torrent URL、队列和磁盘检查。后续迭代才运行的内容以"尚不支持"拒绝：客户端的
分类的 `media_library`。客户端的 RSS 自动下载（`rss`）从 I159 起运行：订阅源由
akit 自己的有界 XML 读取器读取，规则的 `re:` 模式由 akio 的正则表达式读取，语法与 Go 相同，
包括 Unicode 类和 POSIX 类（akio 的 A326）。客户端的 `access`、其连接限制和 `disk_queue_bytes`
以及种子或分类的 `max_conns` 和 `upload_slots` 从 I154b 起运行，重载时原地设置。私有 tracker（`auth`，I159）接受 `media_auth` 策略的 passkey：其用户的 passkey 与
fit 的相同，经 UDP 时 passkey 放在 BEP 41 的 URL 数据中。有 `store` 时（I159），多个实例的 tracker
经由 Redis 共享其 swarm（键和脚本与 fit 的相同），如同一个 tracker 应答；每个实例仍立即从自己的内存应答，
每次往返都由 store 自己的线程完成，Redis 不可达时继续从内存应答。

```fit
bittorrent {
	client {
		listen :6881
		data_dir /var/lib/akit/bt
		limits { upload_rate 1048576; seed_ratio 2 }
	}
	tracker { listen :6969 }
}
```

### `bittorrent`

<!-- BEGIN GENERATED: bittorrent -->
<a id="cfg-bittorrent"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-bittorrent)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `client` | [对象](#cfg-bittorrent-client) |  |  |
| `tracker` | [对象](#cfg-bittorrent-tracker) |  |  |
<!-- END GENERATED -->

### `bittorrent.client`

<!-- BEGIN GENERATED: bittorrent.client -->
<a id="cfg-bittorrent-client"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-bittorrent-client)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `data_dir` | 字符串 | 必填 |  |
| `listen` | 字符串 | 必填 |  |
| `access` | [对象](#cfg-bittorrent-client-access) |  |  |
| `alt_speed` | [对象](#cfg-bittorrent-client-alt-speed) |  |  |
| `categories` | [对象](#cfg-bittorrent-client-categories)的列表 |  |  |
| `console` | [对象](#cfg-bittorrent-client-console) |  |  |
| `dht` | 布尔值 | `true` |  |
| `disk_queue_bytes` | 整数，≥ 0 | `67108864` |  |
| `disk_workers` | 整数，0 到 64 |  |  |
| `download_dir` | 字符串 |  |  |
| `encryption` | 字符串：`allow`、`prefer`、`require` | `"prefer"` |  |
| `limits` | [对象](#cfg-bittorrent-client-limits) |  |  |
| `lsd` | 布尔值 |  |  |
| `pex` | 布尔值 | `true` |  |
| `publish` | [对象](#cfg-bittorrent-client-publish)的列表 |  |  |
| `rss` | [对象](#cfg-bittorrent-client-rss) |  |  |
| `save_interval` | 时长 | `"5s"` |  |
| `url_timeout` | 时长 | `"30s"` |  |
| `utp` | 布尔值 | `true` |  |
| `watch_dir` | 字符串 |  |  |
| `watch_interval` | 时长 | `"10s"` |  |
| `watch_max_files` | 整数，0 到 10000 | `100` |  |
<!-- END GENERATED -->

### `bittorrent.client.categories[]`

<!-- BEGIN GENERATED: bittorrent.client.categories[] -->
<a id="cfg-bittorrent-client-categories"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-bittorrent-client-categories)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `name` | 字符串 | 必填 |  |
| `dir` | 字符串 |  |  |
| `limits` | [对象](#cfg-bittorrent-client-categories-limits) |  |  |
| `media_library` | 字符串 |  |  |
<!-- END GENERATED -->

### `bittorrent.client.categories[].limits`

<!-- BEGIN GENERATED: bittorrent.client.categories[].limits -->
<a id="cfg-bittorrent-client-categories-limits"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-bittorrent-client-categories-limits)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `download_rate` | 整数 |  |  |
| `max_conns` | 整数 |  |  |
| `seed_ratio` | 数 |  |  |
| `seed_time` | 时长 |  |  |
| `upload_rate` | 整数 |  |  |
| `upload_slots` | 整数 |  |  |
<!-- END GENERATED -->

### `bittorrent.client.alt_speed`

<!-- BEGIN GENERATED: bittorrent.client.alt_speed -->
<a id="cfg-bittorrent-client-alt-speed"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-bittorrent-client-alt-speed)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `download_rate` | 整数，≥ 0 |  |  |
| `schedules` | [对象](#cfg-bittorrent-client-alt-speed-schedules)的列表 |  |  |
| `time_zone` | 字符串 |  |  |
| `upload_rate` | 整数，≥ 0 |  |  |
<!-- END GENERATED -->

### `bittorrent.client.alt_speed.schedules[]`

<!-- BEGIN GENERATED: bittorrent.client.alt_speed.schedules[] -->
<a id="cfg-bittorrent-client-alt-speed-schedules"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-bittorrent-client-alt-speed-schedules)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `from` | 字符串 | 必填 |  |
| `to` | 字符串 | 必填 |  |
| `days` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `bittorrent.client.publish[]`

<!-- BEGIN GENERATED: bittorrent.client.publish[] -->
<a id="cfg-bittorrent-client-publish"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-bittorrent-client-publish)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `dir` | 字符串 | 必填 |  |
| `name` | 字符串 | 必填 |  |
| `announce` | 字符串的列表 |  |  |
| `check_interval` | 时长 | `"10s"` |  |
| `exclude` | 字符串的列表 |  |  |
| `files` | 字符串的列表 |  |  |
| `max_files` | 整数，0 到 100000 | `1000` |  |
| `max_hashing` | 整数，0 到 16 | `1` |  |
| `max_total_bytes` | 整数，≥ 0 | `1099511627776` |  |
| `mode` | 字符串：`per_file`、`whole_dir` | `"per_file"` |  |
| `piece_length` | 整数，0 到 67108864 |  |  |
| `private` | 布尔值 |  |  |
| `web_seed` | 字符串 |  |  |
<!-- END GENERATED -->

### `bittorrent.client.rss`

<!-- BEGIN GENERATED: bittorrent.client.rss -->
<a id="cfg-bittorrent-client-rss"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-bittorrent-client-rss)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `feeds` | [对象](#cfg-bittorrent-client-rss-feeds)的列表 |  |  |
| `history_size` | 整数，0 到 10000 | `1000` |  |
| `max_feed_bytes` | 整数，0 到 33554432 | `4194304` |  |
| `rules` | [对象](#cfg-bittorrent-client-rss-rules)的列表 |  |  |
| `timeout` | 时长 | `"30s"` |  |
<!-- END GENERATED -->

### `bittorrent.client.rss.feeds[]`

<!-- BEGIN GENERATED: bittorrent.client.rss.feeds[] -->
<a id="cfg-bittorrent-client-rss-feeds"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-bittorrent-client-rss-feeds)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `name` | 字符串 | 必填 |  |
| `url` | 字符串 | 必填 |  |
| `enabled` | 布尔值 | `true` |  |
| `headers` | 值为字符串的映射 |  |  |
| `headers_env` | 值为字符串的映射 |  |  |
| `interval` | 时长 | `"15m"` |  |
| `max_items` | 整数，0 到 1000 | `200` |  |
<!-- END GENERATED -->

### `bittorrent.client.rss.rules[]`

<!-- BEGIN GENERATED: bittorrent.client.rss.rules[] -->
<a id="cfg-bittorrent-client-rss-rules"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-bittorrent-client-rss-rules)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `name` | 字符串 | 必填 |  |
| `category` | 字符串 |  |  |
| `enabled` | 布尔值 | `true` |  |
| `episodes` | 布尔值 |  |  |
| `exclude` | 字符串的列表 |  | **akit：**与 `patterns` 相同：`re:` 使用 akio 的正则表达式，语法与 Go 相同（akio 的 A326）。 |
| `feeds` | 字符串的列表 |  |  |
| `max_per_poll` | 整数，0 到 100 | `5` |  |
| `max_size` | 整数，≥ 0 |  |  |
| `min_size` | 整数，≥ 0 |  |  |
| `patterns` | 字符串的列表 |  | **akit：**`re:` 之后的模式由 akio 的正则表达式（`akio-regex`，耗时与标题长度成线性）编译，语法与 Go 相同，`\d`、`\w` 和 `\b` 与 Go 一样只匹配 ASCII，支持 Unicode 类（`\p{Han}`）、POSIX 类（`[[:alpha:]]`）和 `\Q...\E`（akio 的 A326）；Unicode 数据为 16.0 版，Go 1.27 为 17.0 版。 |
| `paused` | 布尔值 |  |  |
<!-- END GENERATED -->

### `bittorrent.client.limits`

<!-- BEGIN GENERATED: bittorrent.client.limits -->
<a id="cfg-bittorrent-client-limits"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-bittorrent-client-limits)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `download_rate` | 整数，≥ 0 |  |  |
| `max_active_downloads` | 整数，≥ 0 |  |  |
| `max_active_seeds` | 整数，≥ 0 |  |  |
| `max_conns` | 整数，≥ 0 | `200` |  |
| `max_conns_per_torrent` | 整数，≥ 0 | `50` |  |
| `max_half_open` | 整数，≥ 0 | `32` |  |
| `max_torrents` | 整数，0 到 100000 | `1000` |  |
| `min_free_bytes` | 整数，≥ 0 | `1073741824` |  |
| `seed_ratio` | 数，≥ 0 |  |  |
| `seed_time` | 时长 |  |  |
| `upload_rate` | 整数，≥ 0 |  |  |
| `upload_slots` | 整数，≥ 0 | `4` |  |
<!-- END GENERATED -->

### `bittorrent.client.access`

<!-- BEGIN GENERATED: bittorrent.client.access -->
<a id="cfg-bittorrent-client-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-bittorrent-client-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `bittorrent.client.console`

<!-- BEGIN GENERATED: bittorrent.client.console -->
<a id="cfg-bittorrent-client-console"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-bittorrent-client-console)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | 必填 |  |
| `users` | [对象](#cfg-bittorrent-client-console-users)的列表 | 必填 |  |
| `access` | [对象](#cfg-bittorrent-client-console-access) |  |  |
| `cert_file` | 字符串 |  |  |
| `key_file` | 字符串 |  |  |
| `max_conns` | 整数，≥ 0 | `32` |  |
| `max_sessions` | 整数，≥ 0 | `64` |  |
| `mptcp` | 布尔值 |  | **尚不支持**（not supported yet）：按名称拒绝。 |
| `session_lifetime` | 时长 | `"12h"` |  |
| `session_timeout` | 时长 | `"30m"` |  |
<!-- END GENERATED -->

### `bittorrent.client.console.users[]`

<!-- BEGIN GENERATED: bittorrent.client.console.users[] -->
<a id="cfg-bittorrent-client-console-users"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-bittorrent-client-console-users)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `password_hash` | 字符串 | 必填 |  |
| `username` | 字符串 | 必填 |  |
<!-- END GENERATED -->

### `bittorrent.client.console.access`

<!-- BEGIN GENERATED: bittorrent.client.console.access -->
<a id="cfg-bittorrent-client-console-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-bittorrent-client-console-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `bittorrent.tracker`

<!-- BEGIN GENERATED: bittorrent.tracker -->
<a id="cfg-bittorrent-tracker"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-bittorrent-tracker)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `access` | [对象](#cfg-bittorrent-tracker-access) |  |  |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `auth` | 字符串 |  |  |
| `console` | [对象](#cfg-bittorrent-tracker-console) |  |  |
| `interval` | 时长 | `"30m"` |  |
| `listen` | 字符串 |  |  |
| `max_numwant` | 整数，0 到 1000 | `200` |  |
| `max_peers` | 整数，0 到 4194304 | `500000` |  |
| `max_peers_per_torrent` | 整数，0 到 65536 | `10000` |  |
| `max_scrape` | 整数，0 到 1000 | `64` |  |
| `max_torrents` | 整数，0 到 1048576 | `100000` |  |
| `min_interval` | 时长 |  |  |
| `peer_ttl` | 时长 | `"1h"` |  |
| `store` | [对象](#cfg-bittorrent-tracker-store) |  |  |
<!-- END GENERATED -->

### `bittorrent.tracker.access`

<!-- BEGIN GENERATED: bittorrent.tracker.access -->
<a id="cfg-bittorrent-tracker-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-bittorrent-tracker-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `bittorrent.tracker.console`

<!-- BEGIN GENERATED: bittorrent.tracker.console -->
<a id="cfg-bittorrent-tracker-console"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-bittorrent-tracker-console)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | 必填 |  |
| `users` | [对象](#cfg-bittorrent-tracker-console-users)的列表 | 必填 |  |
| `access` | [对象](#cfg-bittorrent-tracker-console-access) |  |  |
| `cert_file` | 字符串 |  |  |
| `key_file` | 字符串 |  |  |
| `max_conns` | 整数，≥ 0 | `32` |  |
| `max_sessions` | 整数，≥ 0 | `64` |  |
| `mptcp` | 布尔值 |  | **尚不支持**（not supported yet）：按名称拒绝。 |
| `session_lifetime` | 时长 | `"12h"` |  |
| `session_timeout` | 时长 | `"30m"` |  |
<!-- END GENERATED -->

### `bittorrent.tracker.console.users[]`

<!-- BEGIN GENERATED: bittorrent.tracker.console.users[] -->
<a id="cfg-bittorrent-tracker-console-users"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-bittorrent-tracker-console-users)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `password_hash` | 字符串 | 必填 |  |
| `username` | 字符串 | 必填 |  |
<!-- END GENERATED -->

### `bittorrent.tracker.console.access`

<!-- BEGIN GENERATED: bittorrent.tracker.console.access -->
<a id="cfg-bittorrent-tracker-console-access"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-bittorrent-tracker-console-access)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow` | 字符串的列表 |  |  |
| `allow_files` | 字符串的列表 |  |  |
| `deny` | 字符串的列表 |  |  |
| `deny_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `bittorrent.tracker.store`

<!-- BEGIN GENERATED: bittorrent.tracker.store -->
<a id="cfg-bittorrent-tracker-store"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-bittorrent-tracker-store)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `cache_peers` | 整数，0 到 1000 | `100` |  |
| `cache_torrents` | 整数，0 到 1048576 | `4096` |  |
| `prefix` | 字符串 | `"fit/bittorrent/tracker/"` |  |
| `queue` | 整数，0 到 1048576 | `65536` |  |
| `redis` | [对象](#cfg-bittorrent-tracker-store-redis) |  |  |
| `refresh` | 时长 | `"5s"` |  |
| `request_timeout` | 时长 | `"2s"` |  |
<!-- END GENERATED -->

### `bittorrent.tracker.store.redis`

<!-- BEGIN GENERATED: bittorrent.tracker.store.redis -->
<a id="cfg-bittorrent-tracker-store-redis"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-bittorrent-tracker-store-redis)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | `"127.0.0.1:6379"` |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `db` | 整数，≥ 0 |  |  |
| `key_file` | 字符串 |  |  |
| `password_file` | 字符串 |  |  |
| `tls` | 布尔值 |  |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

## 同步

`sync` 包含 fit 的同步角色（[fit 的决策 036](https://github.com/lesismal/fit/blob/main/docs/decisions/036-sync.md)）：
管道从源读取记录，经过各个转换，写入各个汇；检查点 `<state_dir>/<pipeline>.json` 只在每个汇都确认了
它所覆盖的记录之后才保存，且从不落在源事务的中间；重启、崩溃或 `kill -9` 之后从它继续，汇以幂等方式
写入，因此它之后的记录会再写一遍并收敛。源与汇之间有界的队列在汇变慢时让源等待；每个汇按记录数、
字节数和时间分批写入。写入失败时以加倍的退避重试，之后由 `on_error` 处理该记录：`stop` 停止管道、
`skip` 跳过，或写入 `dead_letter` 汇。记录及其规范 JSON、检查点文件和死信都与 fit 的相同，因此管道
可以带着它的文件在 fit 与 akit 之间迁移。每个管道运行在自己的线程上（`akit-sync`），从不在 akio
的 I/O 线程上。重新加载会启动新增的管道、停止移除的管道，只重启设置有变化的管道。

akit 提供源 `generate` 以及汇 `memory` 和 `stdout`（I170），用于试用和测试；还提供 fit 的内置
转换（I171）：`filter`、`route`、`fields`、`key`、`cast`、`mask` 和 `envelope`，按顺序串联，无论其中
多少个修改记录，一条记录只复制一次；若某个 `key` 依据的字段被它之前的转换移除（`fields` 删除、重命名、
嵌入或展开该字段，`mask` 使用 `null`，`envelope` 使用 `pair` 或 `debezium`），配置会被拒绝，以保证删除
记录保留其键。`mask` 的 HMAC 密钥在管道加载时从 `key_env` 指定的环境变量读取：`akit validate` 也需要该
变量。

WebAssembly 插件（I172，fit 的 I165）即转换、源和汇 `wasm`，运行在 akio-wasm 的实例池上，从不在
I/O 线程上：转换插件导出 `akit_sync_transform`，按批接收记录，每次调用 `batch_records` 条，同时在
`instances` 个实例上运行，为每条记录发出零条或多条记录，因而可以丢弃、修改、拆分和路由记录；源导出
`akit_sync_poll`，接收其检查点，返回记录和下一个检查点；汇导出 `akit_sync_write`。其 ABI 即 fit 的，
名称按请求 ABI 的方式改名（宿主模块 `akit_sync`，导出 `akit_sync_*`，[决策
037](../decisions/037-akit-names.zh-CN.md)）；记录以 fit 的二进制形式传递，对不要求该形式的插件则以
规范 JSON 传递。连接器只能通过 akit 的 HTTP 客户端访问 `allow_hosts` 列出的主机，没有自己的套接字；
转换插件不能访问任何主机。每次调用都受 `timeout` 和 `max_memory_bytes` 限制：超出其一、陷入（trap）
或误用 ABI 的调用使其记录失败，由 `on_error` 处理，检查点保持不动。编解码器 `wasm`
（`akit_sync_decode`、`akit_sync_encode`）服务于每个接收编解码器的连接器。

fit 的每个连接器都已支持，转换 `embed`、批处理作业（`job`）和 `checkpoint: sink` 也是：[同步指南](../guides/sync.zh-CN.md)
逐一讲解，附有可以起步的配置，以及每个源对其服务器的要求。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines {
		name trial
		mode once
		source generate { records 1000; tx_size 10 }
		sinks { name out; sink stdout }
	}
}
```

### `sync`

<!-- BEGIN GENERATED: sync -->
<a id="cfg-sync"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `state_dir` | 字符串 | 必填 |  |
| `pipelines` | [对象](#cfg-sync-pipelines)的列表 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[]`

<!-- BEGIN GENERATED: sync.pipelines[] -->
<a id="cfg-sync-pipelines"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `name` | 字符串 | 必填 |  |
| `sinks` | [对象](#cfg-sync-pipelines-sinks)的列表 | 必填 |  |
| `source` | [对象](#cfg-sync-pipelines-source) | 必填 |  |
| `checkpoint_interval` | 时长 | `"5s"` |  |
| `dead_letter` | [对象](#cfg-sync-pipelines-dead-letter) |  |  |
| `job` | [对象](#cfg-sync-pipelines-job) |  |  |
| `mode` | 字符串：`stream`、`once` | `"stream"` |  |
| `on_error` | 字符串：`stop`、`skip`、`dead_letter` | `"stop"` |  |
| `queue` | [对象](#cfg-sync-pipelines-queue) |  |  |
| `retry` | [对象](#cfg-sync-pipelines-retry) |  |  |
| `transforms` | [对象](#cfg-sync-pipelines-transforms)的列表 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source`

<!-- BEGIN GENERATED: sync.pipelines[].source -->
<a id="cfg-sync-pipelines-source"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`clickhouse`、`doris`、`elasticsearch`、`file`、`generate`、`http`、`kafka`、`mongo`、`mqtt`、`mssql`、`mysql`、`nats`、`postgres`、`pulsar`、`rabbitmq`、`redis`、`s3`、`tidb`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<generate>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<generate>.params -->
<a id="cfg-sync-pipelines-source-generate-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-generate-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `chunk_records` | 整数，≥ 0 |  |  |
| `interval` | 时长 |  |  |
| `namespace` | 字符串 | `"generate.records"` |  |
| `records` | 整数，≥ 0 |  |  |
| `tx_size` | 整数，0 到 100000 | `1` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<wasm>.params -->
<a id="cfg-sync-pipelines-source-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `allow_hosts` | 字符串的列表 |  | **akit：**akit 的客户端不跟随重定向（重定向可能越过这些主机），并拒绝带用户信息的 URL；一个请求的 JSON（含请求体）最多 16 MiB。 |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `max_response_bytes` | 整数，≥ 0 | `4194304` |  |
| `poll_interval` | 时长 | `"1s"` |  |
| `timeout` | 时长 | `"30s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<file>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<file>.params -->
<a id="cfg-sync-pipelines-source-file-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-file-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `paths` | 字符串的列表 | 必填 | **akit：**每次扫描对一个路径或通配符最多查看 2 × max_files + 1024 个名字，到此为止时会有警告；不是 UTF-8 的文件名永远不会被匹配。 |
| `close_after` | 时长 | `"1m"` |  |
| `codec` | [对象](#cfg-sync-pipelines-source-file-params-codec) |  | **akit：**不是 UTF-8 的行：line 和 csv 把其中的坏字节换成 U+FFFD 来读，json 拒绝它（它成为一条带着该行和错误的记录）。 |
| `fingerprint_bytes` | 整数，0 到 65536 | `1024` |  |
| `max_files` | 整数，0 到 10000000 | `100000` |  |
| `max_line_bytes` | 整数，0 到 67108864 | `1048576` |  |
| `max_open_files` | 整数，0 到 65536 | `256` |  |
| `multiline` | [对象](#cfg-sync-pipelines-source-file-params-multiline) |  |  |
| `poll_interval` | 时长 | `"250ms"` |  |
| `scan_interval` | 时长 | `"10s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<file>.params.multiline`

<!-- BEGIN GENERATED: sync.pipelines[].source<file>.params.multiline -->
<a id="cfg-sync-pipelines-source-file-params-multiline"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-file-params-multiline)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `start` | 字符串 | 必填 |  |
| `max_lines` | 整数，0 到 100000 | `500` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<file>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].source<file>.params.codec -->
<a id="cfg-sync-pipelines-source-file-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-file-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<file>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<file>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-source-file-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-file-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<file>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<file>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-source-file-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-file-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<file>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<file>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-source-file-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-file-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<file>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<file>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-source-file-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-file-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<file>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<file>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-source-file-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-file-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<file>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<file>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-source-file-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-file-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<file>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<file>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-source-file-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-file-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<mongo>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<mongo>.params -->
<a id="cfg-sync-pipelines-source-mongo-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-mongo-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `auth_source` | 字符串 |  |  |
| `batch_size` | 整数，0 到 100000 | `1000` |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `chunk_documents` | 整数，≥ 0 | `100000` |  |
| `collections` | 字符串的列表 |  |  |
| `connect_timeout` | 时长 | `"10s"` |  |
| `database` | 字符串 |  |  |
| `full_document` | 字符串：`updateLookup`、`whenAvailable`、`required` | `"updateLookup"` |  |
| `full_document_before_change` | 字符串：`off`、`whenAvailable`、`required` | `"off"` |  |
| `hosts` | 字符串的列表 |  |  |
| `key_file` | 字符串 |  |  |
| `max_await` | 时长 | `"1s"` |  |
| `max_conns` | 整数，0 到 1000 | `4` |  |
| `password_env` | 字符串 |  |  |
| `replica_set` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `snapshot` | 字符串：`initial`、`never` | `"initial"` |  |
| `timeout` | 时长 | `"60s"` |  |
| `tls` | 布尔值 |  |  |
| `uri` | 字符串 |  |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<mssql>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<mssql>.params -->
<a id="cfg-sync-pipelines-source-mssql-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-mssql-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `database` | 字符串 | 必填 |  |
| `address` | 字符串 | `"127.0.0.1:1433"` |  |
| `auth` | [对象](#cfg-sync-pipelines-source-mssql-params-auth) |  | **akit：**Windows 登录，用 Kerberos（在 SPNEGO 中，检查服务器的 AP-REP；只用 AES，经 TCP 连 KDC）或 NTLMv2（较弱：服务器不被认证，交换可被离线猜测），以及用访问令牌的 Entra ID（服务主体的密钥或证书、托管标识，或来自变量或文件的令牌）（I206b）。Kerberos 已对着 MIT KDC 和 Linux 上的 SQL Server 2022 测试，后者接受票据，然后因没有 Active Directory 拒绝登录；NTLM 对着 MS-NLMP 的向量和替身服务器测试；Entra ID 对着替身令牌端点测试，未对着 Azure。 |
| `batch_size` | 整数，0 到 100000 | `1000` |  |
| `ca_file` | 字符串 |  |  |
| `encrypt` | 字符串：`on`、`strict`、`off` | `"on"` |  |
| `exclude` | 字符串的列表 |  |  |
| `keys` | 值为字符串的列表的映射 |  |  |
| `mode` | 字符串：`cdc`、`change_tracking` | `"cdc"` |  |
| `password_env` | 字符串 |  |  |
| `poll_interval` | 时长 | `"500ms"` |  |
| `server_name` | 字符串 |  |  |
| `snapshot` | 字符串：`initial`、`always`、`never` | `"initial"` |  |
| `tables` | 字符串的列表 |  |  |
| `timeout` | 时长 | `"60s"` |  |
| `username` | 字符串 |  |  |
| `window_rows` | 整数，0 到 1000000 | `10000` |  |
| `window_transactions` | 整数，0 到 100000 | `1000` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<mssql>.params.auth`

<!-- BEGIN GENERATED: sync.pipelines[].source<mssql>.params.auth -->
<a id="cfg-sync-pipelines-source-mssql-params-auth"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-mssql-params-auth)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `method` | 字符串：`entra`、`kerberos`、`ntlm` | 必填 |  |
| `authority` | 字符串 | `"https://login.microsoftonline.com"` |  |
| `client_certificate_file` | 字符串 |  |  |
| `client_id` | 字符串 |  |  |
| `client_secret_env` | 字符串 |  |  |
| `kdc` | 字符串的列表 |  |  |
| `keytab_file` | 字符串 |  |  |
| `krb5_conf` | 字符串 | `"/etc/krb5.conf"` |  |
| `managed_identity` | 布尔值 |  |  |
| `realm` | 字符串 |  |  |
| `spn` | 字符串 |  |  |
| `tenant_id` | 字符串 |  |  |
| `token_env` | 字符串 |  |  |
| `token_file` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<mysql>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<mysql>.params -->
<a id="cfg-sync-pipelines-source-mysql-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-mysql-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `server_id` | 整数，≥ 0 | 必填 |  |
| `username` | 字符串 | 必填 |  |
| `address` | 字符串 | `"127.0.0.1:3306"` |  |
| `batch_size` | 整数，0 到 100000 | `1000` |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `chunk_rows` | 整数，≥ 0 | `100000` |  |
| `exclude` | 字符串的列表 |  |  |
| `heartbeat` | 时长 | `"10s"` |  |
| `key_file` | 字符串 |  |  |
| `keys` | 值为字符串的列表的映射 |  |  |
| `password_env` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `server_public_key_file` | 字符串 |  |  |
| `snapshot` | 字符串：`initial`、`always`、`never` | `"initial"` | **akit：**没有检查点的管道在第一条记录之前保存流的起点，never 也一样（fit 只在快照前后保存）：binlog 的位置、尚未开始的快照，使在第一条记录被确认之前停止的运行重新读取快照并从那里读流，而不是从更晚的位置读而错过其间的变更（I182）。 |
| `tables` | 字符串的列表 |  |  |
| `timeout` | 时长 | `"60s"` |  |
| `tls` | 布尔值 |  |  |
| `tls_rsa` | 布尔值 |  | **akit：**true 会被拒绝：akio-tls 没有 RSA 密钥交换，而 MySQL 5.7 的镜像除 DHE 外只提供它。连接 5.7 时不用 tls，密码用 server_public_key_file 的公钥加密发送（I181）。 |
<!-- END GENERATED -->

### `sync.pipelines[].source<redis>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<redis>.params -->
<a id="cfg-sync-pipelines-source-redis-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-redis-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `streams` | 字符串的列表 | 必填 |  |
| `address` | 字符串 | `"127.0.0.1:6379"` |  |
| `block` | 时长 | `"5s"` |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `count` | 整数，0 到 100000 | `1000` |  |
| `db` | 整数，≥ 0 |  |  |
| `form` | 字符串：`fields`、`record` | `"fields"` |  |
| `key_file` | 字符串 |  |  |
| `namespace` | 字符串 |  |  |
| `password_env` | 字符串 |  |  |
| `protocol` | 整数，0 到 3 |  |  |
| `server_name` | 字符串 |  |  |
| `snapshot` | 字符串：`initial`、`never` | `"initial"` |  |
| `timeout` | 时长 | `"10s"` |  |
| `tls` | 布尔值 |  |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<tidb>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<tidb>.params -->
<a id="cfg-sync-pipelines-source-tidb-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-tidb-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `kafka` | [对象](#cfg-sync-pipelines-source-tidb-params-kafka) | 必填 |  |
| `address` | 字符串 | `"127.0.0.1:4000"` |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `key_file` | 字符串 |  |  |
| `page_rows` | 整数，0 到 100000 | `1000` |  |
| `password_env` | 字符串 |  |  |
| `protocol` | 字符串：`canal-json`、`simple` | `"canal-json"` |  |
| `server_name` | 字符串 |  |  |
| `snapshot` | 字符串：`initial`、`never` | `"initial"` |  |
| `tables` | 字符串的列表 |  |  |
| `time_zone` | 字符串 | `"UTC"` |  |
| `timeout` | 时长 | `"60s"` |  |
| `tls` | 布尔值 |  |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<tidb>.params.kafka`

<!-- BEGIN GENERATED: sync.pipelines[].source<tidb>.params.kafka -->
<a id="cfg-sync-pipelines-source-tidb-params-kafka"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-tidb-params-kafka)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `brokers` | 字符串的列表 | 必填 |  |
| `topics` | 字符串的列表 | 必填 |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `client_id` | 字符串 | `"fit-sync"` |  |
| `codec` | [对象](#cfg-sync-pipelines-source-tidb-params-kafka-codec) |  |  |
| `key_file` | 字符串 |  |  |
| `max_wait` | 时长 | `"500ms"` |  |
| `namespace` | 字符串 |  |  |
| `offset_reset` | 字符串：`error`、`earliest`、`latest` | `"error"` |  |
| `partition_max_bytes` | 整数，≥ 0 | `1048576` |  |
| `password_env` | 字符串 |  |  |
| `read_uncommitted` | 布尔值 |  |  |
| `sasl` | 字符串：`PLAIN`、`SCRAM-SHA-256`、`SCRAM-SHA-512` |  |  |
| `server_name` | 字符串 |  |  |
| `start` | 字符串：`earliest`、`latest` | `"earliest"` |  |
| `timeout` | 时长 | `"30s"` |  |
| `tls` | 布尔值 |  |  |
| `tombstones` | 字符串：`delete`、`skip` | `"delete"` |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<tidb>.params.kafka.codec`

<!-- BEGIN GENERATED: sync.pipelines[].source<tidb>.params.kafka.codec -->
<a id="cfg-sync-pipelines-source-tidb-params-kafka-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-tidb-params-kafka-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 | **尚不支持**（not supported yet）：按名称拒绝。 |
| `params` | 对象 |  | **尚不支持**（not supported yet）：按名称拒绝。 |
<!-- END GENERATED -->

### `sync.pipelines[].source<kafka>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<kafka>.params -->
<a id="cfg-sync-pipelines-source-kafka-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-kafka-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `brokers` | 字符串的列表 | 必填 |  |
| `topics` | 字符串的列表 | 必填 |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `client_id` | 字符串 | `"fit-sync"` |  |
| `codec` | [对象](#cfg-sync-pipelines-source-kafka-params-codec) |  |  |
| `key_file` | 字符串 |  |  |
| `max_wait` | 时长 | `"500ms"` |  |
| `namespace` | 字符串 |  |  |
| `offset_reset` | 字符串：`error`、`earliest`、`latest` | `"error"` |  |
| `partition_max_bytes` | 整数，≥ 0 | `1048576` |  |
| `password_env` | 字符串 |  |  |
| `read_uncommitted` | 布尔值 |  |  |
| `sasl` | 字符串：`PLAIN`、`SCRAM-SHA-256`、`SCRAM-SHA-512` |  |  |
| `server_name` | 字符串 |  |  |
| `start` | 字符串：`earliest`、`latest` | `"earliest"` |  |
| `timeout` | 时长 | `"30s"` |  |
| `tls` | 布尔值 |  |  |
| `tombstones` | 字符串：`delete`、`skip` | `"delete"` |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<kafka>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].source<kafka>.params.codec -->
<a id="cfg-sync-pipelines-source-kafka-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-kafka-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<kafka>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<kafka>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-source-kafka-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-kafka-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<kafka>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<kafka>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-source-kafka-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-kafka-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<kafka>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<kafka>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-source-kafka-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-kafka-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<kafka>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<kafka>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-source-kafka-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-kafka-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<kafka>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<kafka>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-source-kafka-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-kafka-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<kafka>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<kafka>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-source-kafka-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-kafka-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<rabbitmq>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<rabbitmq>.params -->
<a id="cfg-sync-pipelines-source-rabbitmq-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-rabbitmq-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `addresses` | 字符串的列表 | 必填 |  |
| `auth` | 字符串：`PLAIN`、`EXTERNAL` | `"PLAIN"` |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `codec` | [对象](#cfg-sync-pipelines-source-rabbitmq-params-codec) |  |  |
| `frame_max` | 整数，≥ 0 | `131072` |  |
| `heartbeat` | 时长 | `"30s"` |  |
| `idle_end` | 时长 | `"2s"` |  |
| `key_file` | 字符串 |  |  |
| `max_message_bytes` | 整数，≥ 0 | `16777216` |  |
| `metadata_field` | 字符串 |  |  |
| `namespace` | 字符串 |  |  |
| `password_env` | 字符串 |  |  |
| `prefetch` | 整数，0 到 65535 | `1000` |  |
| `queues` | 字符串的列表 |  |  |
| `server_name` | 字符串 |  |  |
| `stream_start` | 字符串：`first`、`last`、`next` | `"first"` |  |
| `streams` | 字符串的列表 |  |  |
| `timeout` | 时长 | `"30s"` |  |
| `tls` | 布尔值 |  |  |
| `username` | 字符串 |  |  |
| `vhost` | 字符串 | `"/"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<rabbitmq>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].source<rabbitmq>.params.codec -->
<a id="cfg-sync-pipelines-source-rabbitmq-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-rabbitmq-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<rabbitmq>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<rabbitmq>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-source-rabbitmq-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-rabbitmq-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<rabbitmq>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<rabbitmq>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-source-rabbitmq-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-rabbitmq-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<rabbitmq>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<rabbitmq>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-source-rabbitmq-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-rabbitmq-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<rabbitmq>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<rabbitmq>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-source-rabbitmq-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-rabbitmq-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<rabbitmq>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<rabbitmq>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-source-rabbitmq-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-rabbitmq-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<rabbitmq>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<rabbitmq>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-source-rabbitmq-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-rabbitmq-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<rabbitmq>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<rabbitmq>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-source-rabbitmq-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-rabbitmq-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<kafka>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<kafka>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-source-kafka-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-kafka-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<mqtt>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<mqtt>.params -->
<a id="cfg-sync-pipelines-source-mqtt-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-mqtt-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `client_id` | 字符串 | 必填 |  |
| `servers` | 字符串的列表 | 必填 |  |
| `topics` | 字符串的列表 | 必填 |  |
| `auth_method` | 字符串：`SCRAM-SHA-1`、`SCRAM-SHA-256`、`SCRAM-SHA-512` |  |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `codec` | [对象](#cfg-sync-pipelines-source-mqtt-params-codec) |  |  |
| `idle` | 时长 | `"5s"` |  |
| `keep_alive` | 时长 | `"60s"` |  |
| `key_file` | 字符串 |  |  |
| `max_packet_size` | 整数，0 到 268435455 | `1048576` |  |
| `namespace` | 字符串 |  |  |
| `password_env` | 字符串 |  |  |
| `qos` | 整数，0 到 2 | `1` |  |
| `receive_maximum` | 整数，0 到 65535 | `128` |  |
| `server_name` | 字符串 |  |  |
| `session_expiry` | 时长 | `"24h"` |  |
| `timeout` | 时长 | `"30s"` |  |
| `tls` | 布尔值 |  |  |
| `username` | 字符串 |  |  |
| `version` | 字符串：`3.1.1`、`5` | `"5"` |  |
| `will` | [对象](#cfg-sync-pipelines-source-mqtt-params-will) |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<mqtt>.params.will`

<!-- BEGIN GENERATED: sync.pipelines[].source<mqtt>.params.will -->
<a id="cfg-sync-pipelines-source-mqtt-params-will"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-mqtt-params-will)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `topic` | 字符串 | 必填 |  |
| `content_type` | 字符串 |  |  |
| `delay` | 时长 |  |  |
| `message_expiry` | 时长 |  |  |
| `payload` | 字符串 |  |  |
| `qos` | 整数，0 到 2 |  |  |
| `retain` | 布尔值 |  |  |
| `user_properties` | 值为字符串的映射 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<mqtt>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].source<mqtt>.params.codec -->
<a id="cfg-sync-pipelines-source-mqtt-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-mqtt-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<mqtt>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<mqtt>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-source-mqtt-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-mqtt-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<mqtt>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<mqtt>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-source-mqtt-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-mqtt-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<mqtt>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<mqtt>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-source-mqtt-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-mqtt-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<mqtt>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<mqtt>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-source-mqtt-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-mqtt-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<mqtt>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<mqtt>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-source-mqtt-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-mqtt-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<mqtt>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<mqtt>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-source-mqtt-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-mqtt-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<mqtt>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<mqtt>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-source-mqtt-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-mqtt-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<pulsar>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<pulsar>.params -->
<a id="cfg-sync-pipelines-source-pulsar-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-pulsar-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `topics` | 字符串的列表 | 必填 |  |
| `url` | 字符串 | 必填 |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `codec` | [对象](#cfg-sync-pipelines-source-pulsar-params-codec) |  |  |
| `key_file` | 字符串 |  |  |
| `metadata_field` | 字符串 |  |  |
| `mode` | 字符串：`reader`、`subscription` | `"reader"` |  |
| `namespace` | 字符串 |  |  |
| `receiver_queue` | 整数，0 到 100000 | `1000` |  |
| `server_name` | 字符串 |  |  |
| `start` | 字符串：`earliest`、`latest` | `"earliest"` |  |
| `subscription` | 字符串 |  |  |
| `subscription_type` | 字符串：`exclusive`、`failover` | `"exclusive"` |  |
| `timeout` | 时长 | `"30s"` |  |
| `token_env` | 字符串 |  |  |
| `tombstones` | 字符串：`delete`、`skip` | `"delete"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<pulsar>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].source<pulsar>.params.codec -->
<a id="cfg-sync-pipelines-source-pulsar-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-pulsar-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<pulsar>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<pulsar>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-source-pulsar-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-pulsar-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<pulsar>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<pulsar>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-source-pulsar-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-pulsar-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<pulsar>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<pulsar>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-source-pulsar-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-pulsar-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<pulsar>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<pulsar>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-source-pulsar-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-pulsar-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<pulsar>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<pulsar>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-source-pulsar-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-pulsar-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<pulsar>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<pulsar>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-source-pulsar-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-pulsar-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<pulsar>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<pulsar>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-source-pulsar-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-pulsar-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<elasticsearch>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<elasticsearch>.params -->
<a id="cfg-sync-pipelines-source-elasticsearch-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-elasticsearch-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `index` | 字符串 | 必填 |  |
| `urls` | 字符串的列表 | 必填 |  |
| `api_key_env` | 字符串 |  |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `chunk_documents` | 整数，≥ 0 | `100000` |  |
| `cursor` | 字符串 |  |  |
| `delay` | 时长 | `"2s"` |  |
| `deleted_field` | 字符串 |  |  |
| `keep_alive` | 时长 | `"5m"` |  |
| `key_file` | 字符串 |  |  |
| `max_page_bytes` | 整数，≥ 0 | `8388608` |  |
| `page_size` | 整数，0 到 10000 | `1000` |  |
| `password_env` | 字符串 |  |  |
| `poll_interval` | 时长 | `"5s"` |  |
| `server_name` | 字符串 |  |  |
| `snapshot` | 字符串：`pit`、`cursor`、`none` | `"pit"` |  |
| `timeout` | 时长 | `"60s"` |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<clickhouse>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<clickhouse>.params -->
<a id="cfg-sync-pipelines-source-clickhouse-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-clickhouse-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `key` | 字符串的列表 | 必填 |  |
| `urls` | 字符串的列表 | 必填 |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `chunk_rows` | 整数，≥ 0 |  |  |
| `cursor` | 字符串 |  |  |
| `database` | 字符串 |  |  |
| `deleted_column` | 字符串 |  |  |
| `key_file` | 字符串 |  |  |
| `namespace` | 字符串 |  |  |
| `page_rows` | 整数，0 到 1000000 | `10000` |  |
| `password_env` | 字符串 |  |  |
| `poll_interval` | 时长 | `"5s"` |  |
| `query` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `settings` | 值为字符串的映射 |  |  |
| `snapshot` | 字符串：`initial`、`never` | `"initial"` |  |
| `table` | 字符串 |  |  |
| `timeout` | 时长 | `"60s"` |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<s3>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<s3>.params -->
<a id="cfg-sync-pipelines-source-s3-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-s3-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `bucket` | 字符串 | 必填 |  |
| `access_key_id` | 字符串 |  |  |
| `addressing` | 字符串：`path`、`virtual` |  |  |
| `ca_file` | 字符串 |  |  |
| `codec` | [对象](#cfg-sync-pipelines-source-s3-params-codec) |  |  |
| `decompress` | 字符串：`auto`、`gzip`、`none` | `"auto"` |  |
| `endpoint` | 字符串 |  |  |
| `max_line_bytes` | 整数，0 到 67108864 | `1048576` |  |
| `namespace` | 字符串 |  |  |
| `poll_interval` | 时长 | `"30s"` |  |
| `prefix` | 字符串 |  |  |
| `range_bytes` | 整数，0 到 67108864 | `8388608` |  |
| `region` | 字符串 | `"us-east-1"` |  |
| `secret_access_key_env` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `session_token_env` | 字符串 |  |  |
| `start_after` | 字符串 |  |  |
| `timeout` | 时长 | `"60s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<s3>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].source<s3>.params.codec -->
<a id="cfg-sync-pipelines-source-s3-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-s3-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<s3>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<s3>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-source-s3-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-s3-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<s3>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<s3>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-source-s3-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-s3-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<s3>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<s3>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-source-s3-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-s3-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<s3>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<s3>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-source-s3-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-s3-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<s3>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<s3>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-source-s3-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-s3-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<s3>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<s3>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-source-s3-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-s3-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<s3>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<s3>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-source-s3-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-s3-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<doris>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<doris>.params -->
<a id="cfg-sync-pipelines-source-doris-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-doris-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `key` | 字符串的列表 | 必填 |  |
| `username` | 字符串 | 必填 |  |
| `address` | 字符串 | `"127.0.0.1:9030"` |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `cursor` | 字符串 |  |  |
| `database` | 字符串 |  |  |
| `deleted_column` | 字符串 |  |  |
| `key_file` | 字符串 |  |  |
| `namespace` | 字符串 |  |  |
| `page_rows` | 整数，0 到 1000000 | `10000` |  |
| `password_env` | 字符串 |  |  |
| `poll_interval` | 时长 | `"5s"` |  |
| `query` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `snapshot` | 字符串：`initial`、`never` | `"initial"` |  |
| `table` | 字符串 |  |  |
| `timeout` | 时长 | `"60s"` |  |
| `tls` | 布尔值 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<postgres>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<postgres>.params -->
<a id="cfg-sync-pipelines-source-postgres-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-postgres-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `database` | 字符串 | 必填 |  |
| `publication` | 字符串 | 必填 |  |
| `slot` | 字符串 | 必填 |  |
| `user` | 字符串 | 必填 |  |
| `address` | 字符串 | `"127.0.0.1:5432"` |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `channel_binding` | 字符串：`prefer`、`require`、`disable` | `"prefer"` |  |
| `chunk_rows` | 整数，≥ 0 | `100000` |  |
| `connect_timeout` | 时长 | `"10s"` |  |
| `create` | 布尔值 |  |  |
| `key_file` | 字符串 |  |  |
| `lag_warning` | 整数，≥ 0 | `1073741824` |  |
| `password_env` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `snapshot` | 字符串：`initial`、`never` | `"initial"` |  |
| `snapshot_parallel` | 整数，0 到 64 | `4` |  |
| `spool_dir` | 字符串 |  |  |
| `sslmode` | 字符串：`disable`、`require`、`verify-ca`、`verify-full` | `"verify-full"` |  |
| `status_interval` | 时长 | `"10s"` | **akit：**流水线保存检查点时以及服务器请求时也会立即发送状态，记录在流水线队列中等待空间时也照常发送；一段静默之后的状态会请求服务器回复，因此服务器沉默超过 `status_interval` 加一分钟时，本次运行失败并重新开始。 |
| `streaming` | 字符串：`auto`、`off` | `"auto"` |  |
| `tables` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<nats>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<nats>.params -->
<a id="cfg-sync-pipelines-source-nats-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-nats-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `servers` | 字符串的列表 | 必填 |  |
| `ack_wait` | 时长 | `"1m"` |  |
| `batch` | 整数，0 到 10000 | `256` |  |
| `buffer` | 整数，0 到 1000000 | `10000` | **akit：**mode 为 core 时，消息随管道取走而读取：管道队列满时连接暂停读取，放不下的消息由 nats-server 的慢消费者限制丢弃，而不是 akit；`buffer` 限制源等待自己的应答时暂存的消息数。 |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `codec` | [对象](#cfg-sync-pipelines-source-nats-params-codec) |  |  |
| `consumer` | 字符串 |  |  |
| `create_consumer` | 布尔值 |  |  |
| `creds_file` | 字符串 |  |  |
| `key_file` | 字符串 |  |  |
| `max_ack_pending` | 整数，≥ 0 | `10000` |  |
| `max_wait` | 时长 | `"5s"` |  |
| `metadata_field` | 字符串 |  |  |
| `mode` | 字符串：`jetstream`、`core` | `"jetstream"` |  |
| `name` | 字符串 | `"fit-sync"` | **akit：**省略时 akit 的连接名为 `akit-sync`，即 fit 的 `fit-sync` 改名（决定 037）。 |
| `namespace` | 字符串 |  |  |
| `nkey_file` | 字符串 |  |  |
| `password_env` | 字符串 |  |  |
| `queue` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `start` | 字符串：`all`、`new` | `"all"` |  |
| `stream` | 字符串 |  |  |
| `subjects` | 字符串的列表 |  |  |
| `timeout` | 时长 | `"10s"` |  |
| `tls` | 布尔值 |  |  |
| `token_env` | 字符串 |  |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<nats>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].source<nats>.params.codec -->
<a id="cfg-sync-pipelines-source-nats-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-nats-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<nats>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<nats>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-source-nats-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-nats-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<nats>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<nats>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-source-nats-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-nats-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<nats>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<nats>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-source-nats-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-nats-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<nats>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<nats>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-source-nats-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-nats-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<nats>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<nats>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-source-nats-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-nats-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<nats>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<nats>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-source-nats-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-nats-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<nats>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<nats>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-source-nats-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-nats-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<http>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<http>.params -->
<a id="cfg-sync-pipelines-source-http-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-http-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `codec` | [对象](#cfg-sync-pipelines-source-http-params-codec) |  |  |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
| `framing` | 字符串：`lines`、`body` | `"lines"` |  |
| `max_pending_bytes` | 整数，≥ 0 | `67108864` |  |
| `max_pending_requests` | 整数，0 到 1000000 | `1024` |  |
| `namespace` | 字符串 | `"http"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<http>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].source<http>.params.codec -->
<a id="cfg-sync-pipelines-source-http-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-http-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<http>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<http>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-source-http-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-http-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<http>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<http>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-source-http-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-http-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<http>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<http>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-source-http-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-http-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<http>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<http>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-source-http-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-http-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<http>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<http>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-source-http-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-http-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<http>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<http>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-source-http-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-http-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].source<http>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].source<http>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-source-http-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-source-http-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[] -->
<a id="cfg-sync-pipelines-transforms"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-transforms)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`cast`、`embed`、`envelope`、`fields`、`filter`、`key`、`mask`、`route`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<filter>.params`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<filter>.params -->
<a id="cfg-sync-pipelines-transforms-filter-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-transforms-filter-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `action` | 字符串：`keep`、`drop` | `"keep"` |  |
| `exclude_namespaces` | 字符串的列表 |  |  |
| `namespaces` | 字符串的列表 |  |  |
| `ops` | 字符串：`insert`、`update`、`delete`、`ddl`、`message`的列表 |  |  |
| `where` | [对象](#cfg-sync-pipelines-transforms-filter-params-where)的列表 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<filter>.params.where[]`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<filter>.params.where[] -->
<a id="cfg-sync-pipelines-transforms-filter-params-where"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-transforms-filter-params-where)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | 必填 |  |
| `equals` | 字符串 |  |  |
| `in` | 字符串的列表 |  |  |
| `present` | 布尔值 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<route>.params`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<route>.params -->
<a id="cfg-sync-pipelines-transforms-route-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-transforms-route-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `map` | 值为字符串的映射 |  |  |
| `rules` | [对象](#cfg-sync-pipelines-transforms-route-params-rules)的列表 |  |  |
| `unmatched` | 字符串：`keep`、`drop` | `"keep"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<route>.params.rules[]`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<route>.params.rules[] -->
<a id="cfg-sync-pipelines-transforms-route-params-rules"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-transforms-route-params-rules)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `match` | 字符串 | 必填 |  |
| `to` | 字符串 | 必填 |  |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<fields>.params`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<fields>.params -->
<a id="cfg-sync-pipelines-transforms-fields-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-transforms-fields-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `drop` | 字符串的列表 |  |  |
| `keep` | 字符串的列表 |  |  |
| `nest` | [对象](#cfg-sync-pipelines-transforms-fields-params-nest)的列表 |  |  |
| `rename` | 值为字符串的映射 |  |  |
| `set` | 值为任意的映射 |  |  |
| `unnest` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<fields>.params.nest[]`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<fields>.params.nest[] -->
<a id="cfg-sync-pipelines-transforms-fields-params-nest"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-transforms-fields-params-nest)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `fields` | 字符串的列表 | 必填 |  |
| `into` | 字符串 | 必填 |  |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<key>.params`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<key>.params -->
<a id="cfg-sync-pipelines-transforms-key-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-transforms-key-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `fields` | 字符串的列表 | 必填 |  |
| `format` | 字符串：`map`、`value`、`join` | `"map"` |  |
| `separator` | 字符串 | `":"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<cast>.params`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<cast>.params -->
<a id="cfg-sync-pipelines-transforms-cast-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-transforms-cast-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `fields` | 值为字符串的映射 | 必填 |  |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<mask>.params`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<mask>.params -->
<a id="cfg-sync-pipelines-transforms-mask-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-transforms-mask-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `fields` | 字符串的列表 | 必填 |  |
| `key_env` | 字符串 |  |  |
| `with` | 字符串：`hmac_sha256`、`sha256`、`null` | `"hmac_sha256"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<envelope>.params`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<envelope>.params -->
<a id="cfg-sync-pipelines-transforms-envelope-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-transforms-envelope-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `deletes` | 字符串：`keep`、`drop`、`rewrite` | `"keep"` |  |
| `meta` | 值为字符串的映射 |  |  |
| `shape` | 字符串：`flat`、`pair`、`debezium` | `"flat"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<embed>.params`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<embed>.params -->
<a id="cfg-sync-pipelines-transforms-embed-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-transforms-embed-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `fields` | 字符串的列表 | 必填 |  |
| `model` | 字符串 | 必填 |  |
| `api_key_env` | 字符串 |  |  |
| `attempts` | 整数，0 到 10 | `3` |  |
| `batch_records` | 整数，0 到 2048 | `64` |  |
| `ca_file` | 字符串 |  |  |
| `cache_bytes` | 整数，≥ 0 | `33554432` |  |
| `dimensions` | 整数，≥ 0 |  | **akit：**最多 65536，应答中向量的数字更多时其记录失败：这是 akit 的上限，fit 没有。 |
| `into` | 字符串 | `"embedding"` |  |
| `max_parallel` | 整数，0 到 16 | `4` | **akit：**流水线的分发线程发送一个请求并等待它；其余请求由该批次自己的作用域线程发送，随批次创建、随批次结束。 |
| `max_text_bytes` | 整数，≥ 0 | `32768` |  |
| `separator` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `timeout` | 时长 | `"30s"` |  |
| `url` | 字符串 |  | **akit：**省略时，变换调用 `llm.proxy.api.address` 所写的地址（通配地址改为回环地址），与 fit 相同；端口为 0 的地址只有运行中的代理知道，会被拒绝：给 api 一个端口，或设置 `url`。 |
<!-- END GENERATED -->

### `sync.pipelines[].transforms[]<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].transforms[]<wasm>.params -->
<a id="cfg-sync-pipelines-transforms-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-transforms-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `batch_records` | 整数，0 到 100000 | `256` |  |
| `config` | 字符串 |  |  |
| `instances` | 整数，0 到 16 |  | **akit：**akit 在转换加载时就创建并初始化全部实例，而不是按需创建（akio-wasm 的实例池）；调用失败后再重新创建。 |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[]`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[] -->
<a id="cfg-sync-pipelines-sinks"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `name` | 字符串 | 必填 |  |
| `sink` | [对象](#cfg-sync-pipelines-sinks-sink) | 必填 |  |
| `batch` | [对象](#cfg-sync-pipelines-sinks-batch) |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink -->
<a id="cfg-sync-pipelines-sinks-sink"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`clickhouse`、`dead_letters`、`doris`、`elasticsearch`、`file`、`http`、`influxdb`、`kafka`、`loki`、`memory`、`milvus`、`mongo`、`mqtt`、`mssql`、`mysql`、`nats`、`otlp_logs`、`postgres`、`pulsar`、`qdrant`、`rabbitmq`、`redis`、`s3`、`stdout`、`tdengine`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<dead_letters>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<dead_letters>.params -->
<a id="cfg-sync-pipelines-sinks-sink-dead-letters-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-dead-letters-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `max_bytes` | 整数，≥ 0 | `67108864` |  |
| `max_records` | 整数，≥ 0 | `10000` |  |
| `path` | 字符串 |  |  |
| `when_full` | 字符串：`refuse`、`drop_oldest` | `"refuse"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<memory>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<memory>.params -->
<a id="cfg-sync-pipelines-sinks-sink-memory-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-memory-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `max_records` | 整数，≥ 0 | `100000` |  |
| `store` | 字符串 | `"default"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<wasm>.params -->
<a id="cfg-sync-pipelines-sinks-sink-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `allow_hosts` | 字符串的列表 |  | **akit：**akit 的客户端不跟随重定向（重定向可能越过这些主机），并拒绝带用户信息的 URL；一个请求的 JSON（含请求体）最多 16 MiB。 |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_response_bytes` | 整数，≥ 0 | `4194304` |  |
| `timeout` | 时长 | `"30s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<file>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<file>.params -->
<a id="cfg-sync-pipelines-sinks-sink-file-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-file-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 | **akit：**文件在第一次写入时经由进程的日志文件打开；同一路径上已有 akit 的日志、访问日志或另一个 file sink 时，在那时拒绝（“akit's log writes ...”），而不是在检查配置时。 |
| `codec` | [对象](#cfg-sync-pipelines-sinks-sink-file-params-codec) |  |  |
| `rotate` | [对象](#cfg-sync-pipelines-sinks-sink-file-params-rotate) |  |  |
| `template` | 字符串 |  |  |
| `time_zone` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<file>.params.rotate`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<file>.params.rotate -->
<a id="cfg-sync-pipelines-sinks-sink-file-params-rotate"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-file-params-rotate)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `compress` | 布尔值 | `true` |  |
| `interval` | 时长 |  |  |
| `max_age` | 时长 | `"720h"` |  |
| `max_bytes` | 整数，≥ 0 | `1073741824` |  |
| `max_files` | 整数，≥ 0 |  |  |
| `max_total_bytes` | 整数，≥ 0 | `1073741824` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<file>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<file>.params.codec -->
<a id="cfg-sync-pipelines-sinks-sink-file-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-file-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<file>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<file>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-sinks-sink-file-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-file-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<file>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<file>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-file-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-file-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<file>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<file>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-sinks-sink-file-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-file-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<file>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<file>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-sinks-sink-file-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-file-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<file>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<file>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-file-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-file-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<file>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<file>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-sinks-sink-file-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-file-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<file>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<file>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-sinks-sink-file-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-file-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<elasticsearch>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<elasticsearch>.params -->
<a id="cfg-sync-pipelines-sinks-sink-elasticsearch-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-elasticsearch-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `urls` | 字符串的列表 | 必填 |  |
| `action` | 字符串：`index`、`create` | `"index"` |  |
| `api_key_env` | 字符串 |  |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `index` | 字符串 | `"{namespace}"` |  |
| `key_file` | 字符串 |  |  |
| `max_request_bytes` | 整数，≥ 0 | `8388608` |  |
| `password_env` | 字符串 |  |  |
| `pipeline` | 字符串 |  |  |
| `routing` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `time_zone` | 字符串 |  |  |
| `timeout` | 时长 | `"60s"` |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mongo>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mongo>.params -->
<a id="cfg-sync-pipelines-sinks-sink-mongo-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-mongo-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `auth_source` | 字符串 |  |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `collection` | 字符串 |  |  |
| `connect_timeout` | 时长 | `"10s"` |  |
| `database` | 字符串 |  |  |
| `hosts` | 字符串的列表 |  |  |
| `journal` | 布尔值 |  |  |
| `key_file` | 字符串 |  |  |
| `max_conns` | 整数，0 到 1000 | `4` |  |
| `max_request_bytes` | 整数，0 到 41943040 | `8388608` |  |
| `password_env` | 字符串 |  |  |
| `replica_set` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `timeout` | 时长 | `"60s"` |  |
| `tls` | 布尔值 |  |  |
| `uri` | 字符串 |  |  |
| `username` | 字符串 |  |  |
| `write_concern` | 字符串 |  |  |
| `write_timeout` | 时长 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mssql>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mssql>.params -->
<a id="cfg-sync-pipelines-sinks-sink-mssql-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-mssql-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | `"127.0.0.1:1433"` |  |
| `auth` | [对象](#cfg-sync-pipelines-sinks-sink-mssql-params-auth) |  | **akit：**Windows 登录，用 Kerberos（在 SPNEGO 中，检查服务器的 AP-REP；只用 AES，经 TCP 连 KDC）或 NTLMv2（较弱：服务器不被认证，交换可被离线猜测），以及用访问令牌的 Entra ID（服务主体的密钥或证书、托管标识，或来自变量或文件的令牌）（I206b）。Kerberos 已对着 MIT KDC 和 Linux 上的 SQL Server 2022 测试，后者接受票据，然后因没有 Active Directory 拒绝登录；NTLM 对着 MS-NLMP 的向量和替身服务器测试；Entra ID 对着替身令牌端点测试，未对着 Azure。 |
| `bulk_rows` | 整数，≥ 0 | `1000` |  |
| `ca_file` | 字符串 |  |  |
| `checkpoint` | 字符串：`file`、`sink` | `"file"` |  |
| `checkpoint_table` | 字符串 | `"_fit_sync_checkpoints"` |  |
| `database` | 字符串 |  |  |
| `ddl` | 字符串：`report`、`stop` | `"report"` |  |
| `encrypt` | 字符串：`on`、`strict`、`off` | `"on"` |  |
| `identity_insert` | 布尔值 |  |  |
| `password_env` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `table` | 字符串 | `"{namespace}"` |  |
| `timeout` | 时长 | `"60s"` |  |
| `transactions` | 字符串：`source`、`batch` | `"source"` |  |
| `upsert` | 字符串：`merge`、`update_insert` | `"merge"` |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mssql>.params.auth`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mssql>.params.auth -->
<a id="cfg-sync-pipelines-sinks-sink-mssql-params-auth"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-mssql-params-auth)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `method` | 字符串：`entra`、`kerberos`、`ntlm` | 必填 |  |
| `authority` | 字符串 | `"https://login.microsoftonline.com"` |  |
| `client_certificate_file` | 字符串 |  |  |
| `client_id` | 字符串 |  |  |
| `client_secret_env` | 字符串 |  |  |
| `kdc` | 字符串的列表 |  |  |
| `keytab_file` | 字符串 |  |  |
| `krb5_conf` | 字符串 | `"/etc/krb5.conf"` |  |
| `managed_identity` | 布尔值 |  |  |
| `realm` | 字符串 |  |  |
| `spn` | 字符串 |  |  |
| `tenant_id` | 字符串 |  |  |
| `token_env` | 字符串 |  |  |
| `token_file` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mysql>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mysql>.params -->
<a id="cfg-sync-pipelines-sinks-sink-mysql-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-mysql-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `username` | 字符串 | 必填 |  |
| `address` | 字符串 | `"127.0.0.1:3306"` |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `checkpoint` | 字符串：`file`、`sink` | `"file"` |  |
| `checkpoint_table` | 字符串 | `"_fit_sync_checkpoints"` |  |
| `database` | 字符串 |  |  |
| `ddl` | 字符串：`report`、`stop` | `"report"` |  |
| `key_file` | 字符串 |  |  |
| `max_transaction_bytes` | 整数，≥ 0 |  | **akit：**对 MySQL 和 MariaDB，akit 也限制事务大小，省略或为 0 时为 256 MiB，而 fit 不设上限：跨批次保持打开的源事务的行保存在内存中，以便在新连接上重写，而 akit 的每个缓冲区都有上限（规则 11）。超过它的源事务会分段提交并给出警告，与对 TiDB 相同；要让更大的事务整体提交，请设更大的值。 |
| `password_env` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `server_public_key_file` | 字符串 |  |  |
| `table` | 字符串 | `"{namespace}"` |  |
| `timeout` | 时长 | `"60s"` |  |
| `tls` | 布尔值 |  |  |
| `tls_rsa` | 布尔值 |  | **akit：**true 会被拒绝：akio-tls 没有 RSA 密钥交换，而 MySQL 5.7 的镜像除 DHE 外只提供它。连接 5.7 时不用 tls，密码用 server_public_key_file 的公钥加密发送（I181、I183）。 |
| `transactions` | 字符串：`source`、`batch` | `"source"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<redis>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<redis>.params -->
<a id="cfg-sync-pipelines-sinks-sink-redis-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-redis-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | `"127.0.0.1:6379"` |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `db` | 整数，≥ 0 |  |  |
| `entry_id` | 字符串：`auto`、`key` | `"auto"` |  |
| `form` | 字符串：`fields`、`record` | `"fields"` |  |
| `key` | 字符串 | `"{namespace}:{key}"` |  |
| `key_file` | 字符串 |  |  |
| `max_len` | 整数，≥ 0 |  |  |
| `max_pipeline` | 整数，0 到 100000 | `1000` |  |
| `mode` | 字符串：`stream`、`keys` | `"stream"` |  |
| `op_field` | 字符串 |  |  |
| `password_env` | 字符串 |  |  |
| `protocol` | 整数，0 到 3 |  |  |
| `server_name` | 字符串 |  |  |
| `stream` | 字符串 | `"{namespace}"` |  |
| `timeout` | 时长 | `"10s"` |  |
| `tls` | 布尔值 |  |  |
| `ttl` | 时长 |  |  |
| `username` | 字符串 |  |  |
| `value` | 字符串：`json`、`record`、`hash` | `"json"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<kafka>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<kafka>.params -->
<a id="cfg-sync-pipelines-sinks-sink-kafka-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-kafka-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `brokers` | 字符串的列表 | 必填 |  |
| `acks` | 字符串：`all`、`leader`、`none` | `"all"` |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `client_id` | 字符串 | `"fit-sync"` |  |
| `codec` | [对象](#cfg-sync-pipelines-sinks-sink-kafka-params-codec) |  |  |
| `compression` | 字符串：`none`、`gzip`、`snappy`、`lz4`、`zstd` | `"lz4"` |  |
| `compression_level` | 整数，0 到 22 |  |  |
| `create_topics` | [对象](#cfg-sync-pipelines-sinks-sink-kafka-params-create-topics) |  |  |
| `deletes` | 字符串：`tombstone`、`encode` | `"tombstone"` |  |
| `key_file` | 字符串 |  |  |
| `max_batch_bytes` | 整数，≥ 0 | `1048576` |  |
| `password_env` | 字符串 |  |  |
| `sasl` | 字符串：`PLAIN`、`SCRAM-SHA-256`、`SCRAM-SHA-512` |  |  |
| `server_name` | 字符串 |  |  |
| `timeout` | 时长 | `"30s"` |  |
| `tls` | 布尔值 |  |  |
| `topic` | 字符串 | `"{namespace}"` |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<kafka>.params.create_topics`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<kafka>.params.create_topics -->
<a id="cfg-sync-pipelines-sinks-sink-kafka-params-create-topics"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-kafka-params-create-topics)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `configs` | 值为字符串的映射 |  |  |
| `partitions` | 整数，≥ 0 |  |  |
| `replication_factor` | 整数，≥ 0 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<kafka>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<kafka>.params.codec -->
<a id="cfg-sync-pipelines-sinks-sink-kafka-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-kafka-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<kafka>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<kafka>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-sinks-sink-kafka-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-kafka-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<kafka>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<kafka>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-kafka-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-kafka-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<kafka>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<kafka>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-sinks-sink-kafka-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-kafka-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<kafka>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<kafka>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-sinks-sink-kafka-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-kafka-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<kafka>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<kafka>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-kafka-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-kafka-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<kafka>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<kafka>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-sinks-sink-kafka-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-kafka-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<rabbitmq>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<rabbitmq>.params -->
<a id="cfg-sync-pipelines-sinks-sink-rabbitmq-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-rabbitmq-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `addresses` | 字符串的列表 | 必填 |  |
| `auth` | 字符串：`PLAIN`、`EXTERNAL` | `"PLAIN"` |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `codec` | [对象](#cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec) |  |  |
| `content_type` | 字符串 |  |  |
| `exchange` | 字符串 |  |  |
| `frame_max` | 整数，≥ 0 | `131072` |  |
| `heartbeat` | 时长 | `"30s"` |  |
| `key_file` | 字符串 |  |  |
| `max_message_bytes` | 整数，≥ 0 | `16777216` |  |
| `password_env` | 字符串 |  |  |
| `routing_key` | 字符串 | `"{namespace}"` |  |
| `server_name` | 字符串 |  |  |
| `timeout` | 时长 | `"30s"` |  |
| `tls` | 布尔值 |  |  |
| `transient` | 布尔值 |  |  |
| `unroutable` | 字符串：`error`、`drop` | `"error"` |  |
| `username` | 字符串 |  |  |
| `vhost` | 字符串 | `"/"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<rabbitmq>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<rabbitmq>.params.codec -->
<a id="cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<rabbitmq>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-rabbitmq-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<kafka>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<kafka>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-sinks-sink-kafka-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-kafka-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mqtt>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mqtt>.params -->
<a id="cfg-sync-pipelines-sinks-sink-mqtt-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-mqtt-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `servers` | 字符串的列表 | 必填 |  |
| `auth_method` | 字符串：`SCRAM-SHA-1`、`SCRAM-SHA-256`、`SCRAM-SHA-512` |  |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `client_id` | 字符串 |  |  |
| `codec` | [对象](#cfg-sync-pipelines-sinks-sink-mqtt-params-codec) |  |  |
| `content_type` | 字符串 |  |  |
| `keep_alive` | 时长 | `"60s"` |  |
| `key_file` | 字符串 |  |  |
| `max_inflight` | 整数，0 到 65535 | `64` |  |
| `max_packet_size` | 整数，0 到 268435455 | `1048576` |  |
| `message_expiry` | 时长 |  |  |
| `password_env` | 字符串 |  |  |
| `qos` | 整数，0 到 2 | `1` |  |
| `retain` | 布尔值 |  |  |
| `server_name` | 字符串 |  |  |
| `timeout` | 时长 | `"30s"` |  |
| `tls` | 布尔值 |  |  |
| `topic` | 字符串 | `"{namespace}"` |  |
| `user_properties` | 值为字符串的映射 |  |  |
| `username` | 字符串 |  |  |
| `version` | 字符串：`3.1.1`、`5` | `"5"` |  |
| `will` | [对象](#cfg-sync-pipelines-sinks-sink-mqtt-params-will) |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mqtt>.params.will`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mqtt>.params.will -->
<a id="cfg-sync-pipelines-sinks-sink-mqtt-params-will"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-mqtt-params-will)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `topic` | 字符串 | 必填 |  |
| `content_type` | 字符串 |  |  |
| `delay` | 时长 |  |  |
| `message_expiry` | 时长 |  |  |
| `payload` | 字符串 |  |  |
| `qos` | 整数，0 到 2 |  |  |
| `retain` | 布尔值 |  |  |
| `user_properties` | 值为字符串的映射 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mqtt>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mqtt>.params.codec -->
<a id="cfg-sync-pipelines-sinks-sink-mqtt-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-mqtt-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mqtt>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mqtt>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-sinks-sink-mqtt-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-mqtt-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mqtt>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mqtt>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-mqtt-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-mqtt-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mqtt>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mqtt>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-sinks-sink-mqtt-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-mqtt-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mqtt>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mqtt>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-sinks-sink-mqtt-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-mqtt-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mqtt>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mqtt>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-mqtt-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-mqtt-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mqtt>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mqtt>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-sinks-sink-mqtt-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-mqtt-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<mqtt>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<mqtt>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-sinks-sink-mqtt-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-mqtt-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<pulsar>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<pulsar>.params -->
<a id="cfg-sync-pipelines-sinks-sink-pulsar-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-pulsar-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `url` | 字符串 | 必填 |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `codec` | [对象](#cfg-sync-pipelines-sinks-sink-pulsar-params-codec) |  |  |
| `compression` | 字符串：`none`、`lz4`、`zlib`、`zstd`、`snappy` | `"lz4"` |  |
| `dedup` | 字符串：`read_back`、`off` | `"read_back"` |  |
| `deletes` | 字符串：`tombstone`、`encode` | `"tombstone"` |  |
| `key_file` | 字符串 |  |  |
| `max_batch_bytes` | 整数，≥ 0 | `1048576` |  |
| `max_batch_messages` | 整数，≥ 0 | `1000` |  |
| `producer_name` | 字符串 | `"fit-sync"` |  |
| `server_name` | 字符串 |  |  |
| `timeout` | 时长 | `"30s"` |  |
| `token_env` | 字符串 |  |  |
| `topic` | 字符串 | `"{namespace}"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<pulsar>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<pulsar>.params.codec -->
<a id="cfg-sync-pipelines-sinks-sink-pulsar-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-pulsar-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<pulsar>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<pulsar>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-sinks-sink-pulsar-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-pulsar-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<pulsar>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<pulsar>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-pulsar-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-pulsar-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<pulsar>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<pulsar>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-sinks-sink-pulsar-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-pulsar-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<pulsar>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<pulsar>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-sinks-sink-pulsar-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-pulsar-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<pulsar>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<pulsar>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-pulsar-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-pulsar-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<pulsar>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<pulsar>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-sinks-sink-pulsar-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-pulsar-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<pulsar>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<pulsar>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-sinks-sink-pulsar-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-pulsar-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<clickhouse>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<clickhouse>.params -->
<a id="cfg-sync-pipelines-sinks-sink-clickhouse-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-clickhouse-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `urls` | 字符串的列表 | 必填 |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `database` | 字符串 |  |  |
| `deleted_column` | 字符串 | `"_deleted"` |  |
| `deletes` | 字符串：`flag`、`delete`、`ignore` | `"flag"` |  |
| `key_file` | 字符串 |  |  |
| `max_request_bytes` | 整数，≥ 0 | `8388608` |  |
| `password_env` | 字符串 |  |  |
| `plain` | 布尔值 |  |  |
| `server_name` | 字符串 |  |  |
| `settings` | 值为字符串的映射 |  |  |
| `table` | 字符串 | `"{namespace}"` |  |
| `timeout` | 时长 | `"60s"` |  |
| `username` | 字符串 |  |  |
| `version_column` | 字符串 | `"_version"` |  |
| `version_field` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<influxdb>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<influxdb>.params -->
<a id="cfg-sync-pipelines-sinks-sink-influxdb-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-influxdb-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `url` | 字符串 | 必填 |  |
| `api` | 字符串：`v2`、`v3`、`v1` | `"v2"` |  |
| `bucket` | 字符串 |  |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `database` | 字符串 |  |  |
| `deletes` | 字符串：`skip`、`fail` | `"skip"` |  |
| `fields` | 字符串的列表 |  |  |
| `gzip` | 布尔值 | `true` |  |
| `key_file` | 字符串 |  |  |
| `max_request_bytes` | 整数，≥ 0 | `4194304` |  |
| `measurement` | 字符串 | `"{namespace}"` |  |
| `org` | 字符串 |  |  |
| `password_env` | 字符串 |  |  |
| `precision` | 字符串：`ns`、`us`、`ms`、`s` | `"ns"` |  |
| `retention_policy` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `tags` | 字符串的列表 |  |  |
| `time_field` | 字符串 |  |  |
| `timeout` | 时长 | `"30s"` |  |
| `token_env` | 字符串 |  |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<tdengine>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<tdengine>.params -->
<a id="cfg-sync-pipelines-sinks-sink-tdengine-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-tdengine-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `database` | 字符串 | 必填 |  |
| `password_env` | 字符串 | 必填 |  |
| `url` | 字符串 | 必填 |  |
| `username` | 字符串 | 必填 |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `deletes` | 字符串：`skip`、`fail` | `"skip"` |  |
| `fields` | 字符串的列表 |  |  |
| `key_file` | 字符串 |  |  |
| `max_request_bytes` | 整数，≥ 0 | `1048576` |  |
| `measurement` | 字符串 | `"{namespace}"` |  |
| `mode` | 字符串：`schemaless`、`sql` | `"schemaless"` |  |
| `precision` | 字符串：`ns`、`us`、`ms` | `"ms"` |  |
| `server_name` | 字符串 |  |  |
| `subtable` | 字符串 |  |  |
| `tags` | 字符串的列表 |  |  |
| `time_column` | 字符串 | `"ts"` |  |
| `time_field` | 字符串 |  |  |
| `timeout` | 时长 | `"30s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<s3>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<s3>.params -->
<a id="cfg-sync-pipelines-sinks-sink-s3-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-s3-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `bucket` | 字符串 | 必填 |  |
| `access_key_id` | 字符串 |  |  |
| `addressing` | 字符串：`path`、`virtual` |  |  |
| `ca_file` | 字符串 |  |  |
| `codec` | [对象](#cfg-sync-pipelines-sinks-sink-s3-params-codec) |  |  |
| `endpoint` | 字符串 |  |  |
| `gzip` | 布尔值 |  |  |
| `key` | 字符串 | `"{namespace}/{date}/{timestamp}-{position}{ext}"` |  |
| `max_object_bytes` | 整数，0 到 5368709120 | `67108864` |  |
| `region` | 字符串 | `"us-east-1"` |  |
| `secret_access_key_env` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `session_token_env` | 字符串 |  |  |
| `timeout` | 时长 | `"60s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<s3>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<s3>.params.codec -->
<a id="cfg-sync-pipelines-sinks-sink-s3-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-s3-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<s3>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<s3>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-sinks-sink-s3-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-s3-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<s3>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<s3>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-s3-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-s3-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<s3>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<s3>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-sinks-sink-s3-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-s3-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<s3>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<s3>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-sinks-sink-s3-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-s3-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<s3>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<s3>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-s3-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-s3-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<s3>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<s3>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-sinks-sink-s3-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-s3-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<s3>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<s3>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-sinks-sink-s3-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-s3-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<doris>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<doris>.params -->
<a id="cfg-sync-pipelines-sinks-sink-doris-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-doris-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `urls` | 字符串的列表 | 必填 |  |
| `username` | 字符串 | 必填 |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `database` | 字符串 |  |  |
| `deletes` | 字符串：`sign`、`ignore` | `"sign"` |  |
| `flavor` | 字符串：`doris`、`starrocks` | `"doris"` |  |
| `format` | 字符串：`json`、`csv` | `"json"` |  |
| `key_file` | 字符串 |  |  |
| `label_prefix` | 字符串 | `"fit"` | **akit：**akit 的检查点还没有 lineage（fit 的 I187）：标签只对数据库、表和这一段记录的 origin 或位置做哈希，与 fit 对没有 lineage 的旧检查点所做的相同，因此流水线在 fit 和 akit 之间迁移时标签不变。重置之后，或在 Doris 的 `label_keep_max_second` 之内重建了表时，要改 `label_prefix`，否则再次读到的记录会被当作已经导入而拒绝。 |
| `max_request_bytes` | 整数，≥ 0 | `16777216` |  |
| `partial_columns` | 布尔值 |  |  |
| `password_env` | 字符串 |  |  |
| `properties` | 值为字符串的映射 |  |  |
| `server_name` | 字符串 |  |  |
| `table` | 字符串 | `"{namespace}"` |  |
| `time_zone` | 字符串 |  |  |
| `timeout` | 时长 | `"60s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<loki>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<loki>.params -->
<a id="cfg-sync-pipelines-sinks-sink-loki-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-loki-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `urls` | 字符串的列表 | 必填 |  |
| `bearer_token_env` | 字符串 |  |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `codec` | [对象](#cfg-sync-pipelines-sinks-sink-loki-params-codec) |  |  |
| `encoding` | 字符串：`protobuf`、`json` | `"protobuf"` |  |
| `key_file` | 字符串 |  |  |
| `labels` | 值为字符串的映射 |  |  |
| `max_request_bytes` | 整数，≥ 0 | `1048576` |  |
| `password_env` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `structured_metadata` | 值为字符串的映射 |  |  |
| `tenant` | 字符串 |  |  |
| `tenant_field` | 字符串 |  |  |
| `timeout` | 时长 | `"60s"` |  |
| `timestamp_field` | 字符串 |  |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<loki>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<loki>.params.codec -->
<a id="cfg-sync-pipelines-sinks-sink-loki-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-loki-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<loki>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<loki>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-sinks-sink-loki-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-loki-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<loki>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<loki>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-loki-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-loki-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<loki>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<loki>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-sinks-sink-loki-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-loki-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<loki>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<loki>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-sinks-sink-loki-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-loki-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<loki>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<loki>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-loki-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-loki-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<loki>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<loki>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-sinks-sink-loki-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-loki-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<loki>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<loki>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-sinks-sink-loki-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-loki-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<otlp_logs>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<otlp_logs>.params -->
<a id="cfg-sync-pipelines-sinks-sink-otlp-logs-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-otlp-logs-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `urls` | 字符串的列表 | 必填 |  |
| `attributes` | 值为字符串的映射 |  |  |
| `bearer_token_env` | 字符串 |  |  |
| `body` | 字符串：`line`、`row` | `"line"` |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `codec` | [对象](#cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec) |  |  |
| `compression` | 字符串：`gzip`、`none` | `"gzip"` |  |
| `encoding` | 字符串：`protobuf`、`json` | `"protobuf"` |  |
| `headers_file` | 字符串 |  |  |
| `key_file` | 字符串 |  |  |
| `max_request_bytes` | 整数，≥ 0 | `4194304` |  |
| `password_env` | 字符串 |  |  |
| `resource` | 值为字符串的映射 |  |  |
| `server_name` | 字符串 |  |  |
| `service_name` | 字符串 | `"fit"` |  |
| `severity_field` | 字符串 |  |  |
| `span_id_field` | 字符串 |  |  |
| `timeout` | 时长 | `"60s"` |  |
| `timestamp_field` | 字符串 |  |  |
| `trace_id_field` | 字符串 |  |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<otlp_logs>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<otlp_logs>.params.codec -->
<a id="cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<qdrant>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<qdrant>.params -->
<a id="cfg-sync-pipelines-sinks-sink-qdrant-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-qdrant-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `collection` | 字符串 | 必填 | **akit：**名称在请求路径中只转义一次，因此含空格等字符的名称原样到达 Qdrant；fit 会转义两次（`a%2520b`）。 |
| `url` | 字符串 | 必填 |  |
| `api_key_env` | 字符串 |  |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `key_file` | 字符串 |  |  |
| `max_request_bytes` | 整数，≥ 0 | `8388608` |  |
| `payload` | 字符串的列表 |  |  |
| `server_name` | 字符串 |  |  |
| `timeout` | 时长 | `"30s"` |  |
| `vector_field` | 字符串 | `"embedding"` |  |
| `vector_name` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<milvus>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<milvus>.params -->
<a id="cfg-sync-pipelines-sinks-sink-milvus-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-milvus-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `collection` | 字符串 | 必填 |  |
| `url` | 字符串 | 必填 |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `database` | 字符串 |  |  |
| `fields` | 字符串的列表 |  |  |
| `key_file` | 字符串 |  |  |
| `max_request_bytes` | 整数，≥ 0 | `8388608` |  |
| `password_env` | 字符串 |  |  |
| `primary_key` | 字符串 | `"id"` |  |
| `server_name` | 字符串 |  |  |
| `timeout` | 时长 | `"30s"` |  |
| `token_env` | 字符串 |  |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<postgres>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<postgres>.params -->
<a id="cfg-sync-pipelines-sinks-sink-postgres-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-postgres-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `user` | 字符串 | 必填 |  |
| `address` | 字符串 | `"127.0.0.1:5432"` |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `channel_binding` | 字符串：`prefer`、`require`、`disable` | `"prefer"` |  |
| `checkpoint` | 字符串：`file`、`sink` | `"file"` |  |
| `checkpoint_table` | 字符串 | `"_fit_sync_checkpoints"` |  |
| `copy` | 字符串：`auto`、`always`、`never` | `"auto"` |  |
| `copy_min_rows` | 整数，≥ 0 | `100` |  |
| `database` | 字符串 |  |  |
| `key_columns` | 字符串的列表 |  |  |
| `key_file` | 字符串 |  |  |
| `max_statement_rows` | 整数，0 到 65535 | `1000` |  |
| `password_env` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `sslmode` | 字符串：`disable`、`require`、`verify-ca`、`verify-full` | `"verify-full"` |  |
| `table` | 字符串 | `"{namespace}"` |  |
| `timeout` | 时长 | `"60s"` | **akit：**每次等待服务器（包括连接）都受它限制，写入开始后超过它，批次便不再发送语句；该批次随即回滚并重试，连接能保留时保留。 |
| `transactions` | 字符串：`batch`、`source` | `"batch"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<otlp_logs>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-otlp-logs-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<nats>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<nats>.params -->
<a id="cfg-sync-pipelines-sinks-sink-nats-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-nats-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `servers` | 字符串的列表 | 必填 |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `codec` | [对象](#cfg-sync-pipelines-sinks-sink-nats-params-codec) |  |  |
| `creds_file` | 字符串 |  |  |
| `key_file` | 字符串 |  |  |
| `max_in_flight` | 整数，0 到 100000 | `256` |  |
| `mode` | 字符串：`jetstream`、`core` | `"jetstream"` |  |
| `name` | 字符串 | `"fit-sync"` | **akit：**省略时 akit 的连接名为 `akit-sync`，即 fit 的 `fit-sync` 改名（决定 037）。 |
| `nkey_file` | 字符串 |  |  |
| `password_env` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `subject` | 字符串 | `"{namespace}"` |  |
| `timeout` | 时长 | `"10s"` |  |
| `tls` | 布尔值 |  |  |
| `token_env` | 字符串 |  |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<nats>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<nats>.params.codec -->
<a id="cfg-sync-pipelines-sinks-sink-nats-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-nats-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<nats>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<nats>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-sinks-sink-nats-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-nats-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<nats>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<nats>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-nats-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-nats-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<nats>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<nats>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-sinks-sink-nats-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-nats-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<nats>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<nats>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-sinks-sink-nats-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-nats-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<nats>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<nats>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-nats-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-nats-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<nats>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<nats>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-sinks-sink-nats-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-nats-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<nats>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<nats>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-sinks-sink-nats-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-nats-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<http>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<http>.params -->
<a id="cfg-sync-pipelines-sinks-sink-http-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-http-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `url` | 字符串 | 必填 |  |
| `bearer_token_env` | 字符串 |  |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `codec` | [对象](#cfg-sync-pipelines-sinks-sink-http-params-codec) |  |  |
| `content_type` | 字符串 |  |  |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
| `format` | 字符串：`ndjson`、`json` | `"ndjson"` |  |
| `headers` | 值为字符串的映射 |  |  |
| `idempotency_header` | 字符串 | `"Idempotency-Key"` |  |
| `key_file` | 字符串 |  |  |
| `max_request_bytes` | 整数，≥ 0 | `8388608` |  |
| `method` | 字符串：`POST`、`PUT` | `"POST"` |  |
| `password_env` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `timeout` | 时长 | `"30s"` |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<http>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<http>.params.codec -->
<a id="cfg-sync-pipelines-sinks-sink-http-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-http-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<http>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<http>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-sinks-sink-http-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-http-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<http>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<http>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-http-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-http-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<http>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<http>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-sinks-sink-http-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-http-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<http>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<http>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-sinks-sink-http-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-http-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<http>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<http>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-sinks-sink-http-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-http-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<http>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<http>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-sinks-sink-http-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-http-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].sink<http>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].sink<http>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-sinks-sink-http-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-sink-http-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].sinks[].batch`

<!-- BEGIN GENERATED: sync.pipelines[].sinks[].batch -->
<a id="cfg-sync-pipelines-sinks-batch"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-sinks-batch)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `max_bytes` | 整数，≥ 0 | `4194304` |  |
| `max_records` | 整数，≥ 0 | `500` |  |
| `max_wait` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter -->
<a id="cfg-sync-pipelines-dead-letter"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `name` | 字符串 | 必填 |  |
| `sink` | [对象](#cfg-sync-pipelines-dead-letter-sink) | 必填 |  |
| `batch` | [对象](#cfg-sync-pipelines-dead-letter-batch) |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink -->
<a id="cfg-sync-pipelines-dead-letter-sink"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`clickhouse`、`dead_letters`、`doris`、`elasticsearch`、`file`、`http`、`influxdb`、`kafka`、`loki`、`memory`、`milvus`、`mongo`、`mqtt`、`mssql`、`mysql`、`nats`、`otlp_logs`、`postgres`、`pulsar`、`qdrant`、`rabbitmq`、`redis`、`s3`、`stdout`、`tdengine`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<dead_letters>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<dead_letters>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-dead-letters-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-dead-letters-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `max_bytes` | 整数，≥ 0 | `67108864` |  |
| `max_records` | 整数，≥ 0 | `10000` |  |
| `path` | 字符串 |  |  |
| `when_full` | 字符串：`refuse`、`drop_oldest` | `"refuse"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<memory>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<memory>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-memory-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-memory-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `max_records` | 整数，≥ 0 | `100000` |  |
| `store` | 字符串 | `"default"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<wasm>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `allow_hosts` | 字符串的列表 |  | **akit：**akit 的客户端不跟随重定向（重定向可能越过这些主机），并拒绝带用户信息的 URL；一个请求的 JSON（含请求体）最多 16 MiB。 |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_response_bytes` | 整数，≥ 0 | `4194304` |  |
| `timeout` | 时长 | `"30s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<file>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<file>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-file-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-file-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 | **akit：**文件在第一次写入时经由进程的日志文件打开；同一路径上已有 akit 的日志、访问日志或另一个 file sink 时，在那时拒绝（“akit's log writes ...”），而不是在检查配置时。 |
| `codec` | [对象](#cfg-sync-pipelines-dead-letter-sink-file-params-codec) |  |  |
| `rotate` | [对象](#cfg-sync-pipelines-dead-letter-sink-file-params-rotate) |  |  |
| `template` | 字符串 |  |  |
| `time_zone` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<file>.params.rotate`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<file>.params.rotate -->
<a id="cfg-sync-pipelines-dead-letter-sink-file-params-rotate"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-file-params-rotate)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `compress` | 布尔值 | `true` |  |
| `interval` | 时长 |  |  |
| `max_age` | 时长 | `"720h"` |  |
| `max_bytes` | 整数，≥ 0 | `1073741824` |  |
| `max_files` | 整数，≥ 0 |  |  |
| `max_total_bytes` | 整数，≥ 0 | `1073741824` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<file>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<file>.params.codec -->
<a id="cfg-sync-pipelines-dead-letter-sink-file-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-file-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<file>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<file>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-file-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-file-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<file>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<file>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-file-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-file-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<file>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<file>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-file-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-file-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<file>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<file>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-file-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-file-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<file>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<file>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-file-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-file-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<file>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<file>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-file-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-file-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<file>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<file>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-file-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-file-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<elasticsearch>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<elasticsearch>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-elasticsearch-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-elasticsearch-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `urls` | 字符串的列表 | 必填 |  |
| `action` | 字符串：`index`、`create` | `"index"` |  |
| `api_key_env` | 字符串 |  |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `index` | 字符串 | `"{namespace}"` |  |
| `key_file` | 字符串 |  |  |
| `max_request_bytes` | 整数，≥ 0 | `8388608` |  |
| `password_env` | 字符串 |  |  |
| `pipeline` | 字符串 |  |  |
| `routing` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `time_zone` | 字符串 |  |  |
| `timeout` | 时长 | `"60s"` |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mongo>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mongo>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-mongo-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-mongo-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `auth_source` | 字符串 |  |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `collection` | 字符串 |  |  |
| `connect_timeout` | 时长 | `"10s"` |  |
| `database` | 字符串 |  |  |
| `hosts` | 字符串的列表 |  |  |
| `journal` | 布尔值 |  |  |
| `key_file` | 字符串 |  |  |
| `max_conns` | 整数，0 到 1000 | `4` |  |
| `max_request_bytes` | 整数，0 到 41943040 | `8388608` |  |
| `password_env` | 字符串 |  |  |
| `replica_set` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `timeout` | 时长 | `"60s"` |  |
| `tls` | 布尔值 |  |  |
| `uri` | 字符串 |  |  |
| `username` | 字符串 |  |  |
| `write_concern` | 字符串 |  |  |
| `write_timeout` | 时长 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mssql>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mssql>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-mssql-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-mssql-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | `"127.0.0.1:1433"` |  |
| `auth` | [对象](#cfg-sync-pipelines-dead-letter-sink-mssql-params-auth) |  | **akit：**Windows 登录，用 Kerberos（在 SPNEGO 中，检查服务器的 AP-REP；只用 AES，经 TCP 连 KDC）或 NTLMv2（较弱：服务器不被认证，交换可被离线猜测），以及用访问令牌的 Entra ID（服务主体的密钥或证书、托管标识，或来自变量或文件的令牌）（I206b）。Kerberos 已对着 MIT KDC 和 Linux 上的 SQL Server 2022 测试，后者接受票据，然后因没有 Active Directory 拒绝登录；NTLM 对着 MS-NLMP 的向量和替身服务器测试；Entra ID 对着替身令牌端点测试，未对着 Azure。 |
| `bulk_rows` | 整数，≥ 0 | `1000` |  |
| `ca_file` | 字符串 |  |  |
| `checkpoint` | 字符串：`file`、`sink` | `"file"` |  |
| `checkpoint_table` | 字符串 | `"_fit_sync_checkpoints"` |  |
| `database` | 字符串 |  |  |
| `ddl` | 字符串：`report`、`stop` | `"report"` |  |
| `encrypt` | 字符串：`on`、`strict`、`off` | `"on"` |  |
| `identity_insert` | 布尔值 |  |  |
| `password_env` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `table` | 字符串 | `"{namespace}"` |  |
| `timeout` | 时长 | `"60s"` |  |
| `transactions` | 字符串：`source`、`batch` | `"source"` |  |
| `upsert` | 字符串：`merge`、`update_insert` | `"merge"` |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mssql>.params.auth`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mssql>.params.auth -->
<a id="cfg-sync-pipelines-dead-letter-sink-mssql-params-auth"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-mssql-params-auth)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `method` | 字符串：`entra`、`kerberos`、`ntlm` | 必填 |  |
| `authority` | 字符串 | `"https://login.microsoftonline.com"` |  |
| `client_certificate_file` | 字符串 |  |  |
| `client_id` | 字符串 |  |  |
| `client_secret_env` | 字符串 |  |  |
| `kdc` | 字符串的列表 |  |  |
| `keytab_file` | 字符串 |  |  |
| `krb5_conf` | 字符串 | `"/etc/krb5.conf"` |  |
| `managed_identity` | 布尔值 |  |  |
| `realm` | 字符串 |  |  |
| `spn` | 字符串 |  |  |
| `tenant_id` | 字符串 |  |  |
| `token_env` | 字符串 |  |  |
| `token_file` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mysql>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mysql>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-mysql-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-mysql-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `username` | 字符串 | 必填 |  |
| `address` | 字符串 | `"127.0.0.1:3306"` |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `checkpoint` | 字符串：`file`、`sink` | `"file"` |  |
| `checkpoint_table` | 字符串 | `"_fit_sync_checkpoints"` |  |
| `database` | 字符串 |  |  |
| `ddl` | 字符串：`report`、`stop` | `"report"` |  |
| `key_file` | 字符串 |  |  |
| `max_transaction_bytes` | 整数，≥ 0 |  | **akit：**对 MySQL 和 MariaDB，akit 也限制事务大小，省略或为 0 时为 256 MiB，而 fit 不设上限：跨批次保持打开的源事务的行保存在内存中，以便在新连接上重写，而 akit 的每个缓冲区都有上限（规则 11）。超过它的源事务会分段提交并给出警告，与对 TiDB 相同；要让更大的事务整体提交，请设更大的值。 |
| `password_env` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `server_public_key_file` | 字符串 |  |  |
| `table` | 字符串 | `"{namespace}"` |  |
| `timeout` | 时长 | `"60s"` |  |
| `tls` | 布尔值 |  |  |
| `tls_rsa` | 布尔值 |  | **akit：**true 会被拒绝：akio-tls 没有 RSA 密钥交换，而 MySQL 5.7 的镜像除 DHE 外只提供它。连接 5.7 时不用 tls，密码用 server_public_key_file 的公钥加密发送（I181、I183）。 |
| `transactions` | 字符串：`source`、`batch` | `"source"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<redis>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<redis>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-redis-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-redis-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | `"127.0.0.1:6379"` |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `db` | 整数，≥ 0 |  |  |
| `entry_id` | 字符串：`auto`、`key` | `"auto"` |  |
| `form` | 字符串：`fields`、`record` | `"fields"` |  |
| `key` | 字符串 | `"{namespace}:{key}"` |  |
| `key_file` | 字符串 |  |  |
| `max_len` | 整数，≥ 0 |  |  |
| `max_pipeline` | 整数，0 到 100000 | `1000` |  |
| `mode` | 字符串：`stream`、`keys` | `"stream"` |  |
| `op_field` | 字符串 |  |  |
| `password_env` | 字符串 |  |  |
| `protocol` | 整数，0 到 3 |  |  |
| `server_name` | 字符串 |  |  |
| `stream` | 字符串 | `"{namespace}"` |  |
| `timeout` | 时长 | `"10s"` |  |
| `tls` | 布尔值 |  |  |
| `ttl` | 时长 |  |  |
| `username` | 字符串 |  |  |
| `value` | 字符串：`json`、`record`、`hash` | `"json"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<kafka>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<kafka>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-kafka-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-kafka-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `brokers` | 字符串的列表 | 必填 |  |
| `acks` | 字符串：`all`、`leader`、`none` | `"all"` |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `client_id` | 字符串 | `"fit-sync"` |  |
| `codec` | [对象](#cfg-sync-pipelines-dead-letter-sink-kafka-params-codec) |  |  |
| `compression` | 字符串：`none`、`gzip`、`snappy`、`lz4`、`zstd` | `"lz4"` |  |
| `compression_level` | 整数，0 到 22 |  |  |
| `create_topics` | [对象](#cfg-sync-pipelines-dead-letter-sink-kafka-params-create-topics) |  |  |
| `deletes` | 字符串：`tombstone`、`encode` | `"tombstone"` |  |
| `key_file` | 字符串 |  |  |
| `max_batch_bytes` | 整数，≥ 0 | `1048576` |  |
| `password_env` | 字符串 |  |  |
| `sasl` | 字符串：`PLAIN`、`SCRAM-SHA-256`、`SCRAM-SHA-512` |  |  |
| `server_name` | 字符串 |  |  |
| `timeout` | 时长 | `"30s"` |  |
| `tls` | 布尔值 |  |  |
| `topic` | 字符串 | `"{namespace}"` |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<kafka>.params.create_topics`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<kafka>.params.create_topics -->
<a id="cfg-sync-pipelines-dead-letter-sink-kafka-params-create-topics"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-kafka-params-create-topics)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `configs` | 值为字符串的映射 |  |  |
| `partitions` | 整数，≥ 0 |  |  |
| `replication_factor` | 整数，≥ 0 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<kafka>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<kafka>.params.codec -->
<a id="cfg-sync-pipelines-dead-letter-sink-kafka-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-kafka-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<kafka>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<kafka>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-kafka-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-kafka-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<kafka>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<kafka>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-kafka-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-kafka-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<kafka>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<kafka>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-kafka-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-kafka-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<kafka>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<kafka>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-kafka-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-kafka-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<kafka>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<kafka>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-kafka-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-kafka-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<kafka>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<kafka>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-kafka-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-kafka-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<rabbitmq>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<rabbitmq>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-rabbitmq-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-rabbitmq-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `addresses` | 字符串的列表 | 必填 |  |
| `auth` | 字符串：`PLAIN`、`EXTERNAL` | `"PLAIN"` |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `codec` | [对象](#cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec) |  |  |
| `content_type` | 字符串 |  |  |
| `exchange` | 字符串 |  |  |
| `frame_max` | 整数，≥ 0 | `131072` |  |
| `heartbeat` | 时长 | `"30s"` |  |
| `key_file` | 字符串 |  |  |
| `max_message_bytes` | 整数，≥ 0 | `16777216` |  |
| `password_env` | 字符串 |  |  |
| `routing_key` | 字符串 | `"{namespace}"` |  |
| `server_name` | 字符串 |  |  |
| `timeout` | 时长 | `"30s"` |  |
| `tls` | 布尔值 |  |  |
| `transient` | 布尔值 |  |  |
| `unroutable` | 字符串：`error`、`drop` | `"error"` |  |
| `username` | 字符串 |  |  |
| `vhost` | 字符串 | `"/"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec -->
<a id="cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<rabbitmq>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-rabbitmq-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<kafka>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<kafka>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-kafka-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-kafka-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mqtt>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mqtt>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-mqtt-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-mqtt-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `servers` | 字符串的列表 | 必填 |  |
| `auth_method` | 字符串：`SCRAM-SHA-1`、`SCRAM-SHA-256`、`SCRAM-SHA-512` |  |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `client_id` | 字符串 |  |  |
| `codec` | [对象](#cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec) |  |  |
| `content_type` | 字符串 |  |  |
| `keep_alive` | 时长 | `"60s"` |  |
| `key_file` | 字符串 |  |  |
| `max_inflight` | 整数，0 到 65535 | `64` |  |
| `max_packet_size` | 整数，0 到 268435455 | `1048576` |  |
| `message_expiry` | 时长 |  |  |
| `password_env` | 字符串 |  |  |
| `qos` | 整数，0 到 2 | `1` |  |
| `retain` | 布尔值 |  |  |
| `server_name` | 字符串 |  |  |
| `timeout` | 时长 | `"30s"` |  |
| `tls` | 布尔值 |  |  |
| `topic` | 字符串 | `"{namespace}"` |  |
| `user_properties` | 值为字符串的映射 |  |  |
| `username` | 字符串 |  |  |
| `version` | 字符串：`3.1.1`、`5` | `"5"` |  |
| `will` | [对象](#cfg-sync-pipelines-dead-letter-sink-mqtt-params-will) |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mqtt>.params.will`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mqtt>.params.will -->
<a id="cfg-sync-pipelines-dead-letter-sink-mqtt-params-will"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-mqtt-params-will)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `topic` | 字符串 | 必填 |  |
| `content_type` | 字符串 |  |  |
| `delay` | 时长 |  |  |
| `message_expiry` | 时长 |  |  |
| `payload` | 字符串 |  |  |
| `qos` | 整数，0 到 2 |  |  |
| `retain` | 布尔值 |  |  |
| `user_properties` | 值为字符串的映射 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mqtt>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mqtt>.params.codec -->
<a id="cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mqtt>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mqtt>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mqtt>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mqtt>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mqtt>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mqtt>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mqtt>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mqtt>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mqtt>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mqtt>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mqtt>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mqtt>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<mqtt>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<mqtt>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-mqtt-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<pulsar>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<pulsar>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-pulsar-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-pulsar-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `url` | 字符串 | 必填 |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `codec` | [对象](#cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec) |  |  |
| `compression` | 字符串：`none`、`lz4`、`zlib`、`zstd`、`snappy` | `"lz4"` |  |
| `dedup` | 字符串：`read_back`、`off` | `"read_back"` |  |
| `deletes` | 字符串：`tombstone`、`encode` | `"tombstone"` |  |
| `key_file` | 字符串 |  |  |
| `max_batch_bytes` | 整数，≥ 0 | `1048576` |  |
| `max_batch_messages` | 整数，≥ 0 | `1000` |  |
| `producer_name` | 字符串 | `"fit-sync"` |  |
| `server_name` | 字符串 |  |  |
| `timeout` | 时长 | `"30s"` |  |
| `token_env` | 字符串 |  |  |
| `topic` | 字符串 | `"{namespace}"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<pulsar>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<pulsar>.params.codec -->
<a id="cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<pulsar>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<pulsar>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<pulsar>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<pulsar>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<pulsar>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<pulsar>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<pulsar>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<pulsar>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<pulsar>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<pulsar>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<pulsar>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<pulsar>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<pulsar>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<pulsar>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-pulsar-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<clickhouse>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<clickhouse>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-clickhouse-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-clickhouse-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `urls` | 字符串的列表 | 必填 |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `database` | 字符串 |  |  |
| `deleted_column` | 字符串 | `"_deleted"` |  |
| `deletes` | 字符串：`flag`、`delete`、`ignore` | `"flag"` |  |
| `key_file` | 字符串 |  |  |
| `max_request_bytes` | 整数，≥ 0 | `8388608` |  |
| `password_env` | 字符串 |  |  |
| `plain` | 布尔值 |  |  |
| `server_name` | 字符串 |  |  |
| `settings` | 值为字符串的映射 |  |  |
| `table` | 字符串 | `"{namespace}"` |  |
| `timeout` | 时长 | `"60s"` |  |
| `username` | 字符串 |  |  |
| `version_column` | 字符串 | `"_version"` |  |
| `version_field` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<influxdb>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<influxdb>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-influxdb-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-influxdb-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `url` | 字符串 | 必填 |  |
| `api` | 字符串：`v2`、`v3`、`v1` | `"v2"` |  |
| `bucket` | 字符串 |  |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `database` | 字符串 |  |  |
| `deletes` | 字符串：`skip`、`fail` | `"skip"` |  |
| `fields` | 字符串的列表 |  |  |
| `gzip` | 布尔值 | `true` |  |
| `key_file` | 字符串 |  |  |
| `max_request_bytes` | 整数，≥ 0 | `4194304` |  |
| `measurement` | 字符串 | `"{namespace}"` |  |
| `org` | 字符串 |  |  |
| `password_env` | 字符串 |  |  |
| `precision` | 字符串：`ns`、`us`、`ms`、`s` | `"ns"` |  |
| `retention_policy` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `tags` | 字符串的列表 |  |  |
| `time_field` | 字符串 |  |  |
| `timeout` | 时长 | `"30s"` |  |
| `token_env` | 字符串 |  |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<tdengine>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<tdengine>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-tdengine-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-tdengine-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `database` | 字符串 | 必填 |  |
| `password_env` | 字符串 | 必填 |  |
| `url` | 字符串 | 必填 |  |
| `username` | 字符串 | 必填 |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `deletes` | 字符串：`skip`、`fail` | `"skip"` |  |
| `fields` | 字符串的列表 |  |  |
| `key_file` | 字符串 |  |  |
| `max_request_bytes` | 整数，≥ 0 | `1048576` |  |
| `measurement` | 字符串 | `"{namespace}"` |  |
| `mode` | 字符串：`schemaless`、`sql` | `"schemaless"` |  |
| `precision` | 字符串：`ns`、`us`、`ms` | `"ms"` |  |
| `server_name` | 字符串 |  |  |
| `subtable` | 字符串 |  |  |
| `tags` | 字符串的列表 |  |  |
| `time_column` | 字符串 | `"ts"` |  |
| `time_field` | 字符串 |  |  |
| `timeout` | 时长 | `"30s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<s3>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<s3>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-s3-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-s3-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `bucket` | 字符串 | 必填 |  |
| `access_key_id` | 字符串 |  |  |
| `addressing` | 字符串：`path`、`virtual` |  |  |
| `ca_file` | 字符串 |  |  |
| `codec` | [对象](#cfg-sync-pipelines-dead-letter-sink-s3-params-codec) |  |  |
| `endpoint` | 字符串 |  |  |
| `gzip` | 布尔值 |  |  |
| `key` | 字符串 | `"{namespace}/{date}/{timestamp}-{position}{ext}"` |  |
| `max_object_bytes` | 整数，0 到 5368709120 | `67108864` |  |
| `region` | 字符串 | `"us-east-1"` |  |
| `secret_access_key_env` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `session_token_env` | 字符串 |  |  |
| `timeout` | 时长 | `"60s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<s3>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<s3>.params.codec -->
<a id="cfg-sync-pipelines-dead-letter-sink-s3-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-s3-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<s3>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<s3>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-s3-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-s3-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<s3>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<s3>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-s3-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-s3-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<s3>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<s3>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-s3-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-s3-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<s3>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<s3>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-s3-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-s3-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<s3>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<s3>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-s3-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-s3-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<s3>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<s3>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-s3-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-s3-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<s3>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<s3>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-s3-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-s3-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<doris>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<doris>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-doris-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-doris-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `urls` | 字符串的列表 | 必填 |  |
| `username` | 字符串 | 必填 |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `database` | 字符串 |  |  |
| `deletes` | 字符串：`sign`、`ignore` | `"sign"` |  |
| `flavor` | 字符串：`doris`、`starrocks` | `"doris"` |  |
| `format` | 字符串：`json`、`csv` | `"json"` |  |
| `key_file` | 字符串 |  |  |
| `label_prefix` | 字符串 | `"fit"` | **akit：**akit 的检查点还没有 lineage（fit 的 I187）：标签只对数据库、表和这一段记录的 origin 或位置做哈希，与 fit 对没有 lineage 的旧检查点所做的相同，因此流水线在 fit 和 akit 之间迁移时标签不变。重置之后，或在 Doris 的 `label_keep_max_second` 之内重建了表时，要改 `label_prefix`，否则再次读到的记录会被当作已经导入而拒绝。 |
| `max_request_bytes` | 整数，≥ 0 | `16777216` |  |
| `partial_columns` | 布尔值 |  |  |
| `password_env` | 字符串 |  |  |
| `properties` | 值为字符串的映射 |  |  |
| `server_name` | 字符串 |  |  |
| `table` | 字符串 | `"{namespace}"` |  |
| `time_zone` | 字符串 |  |  |
| `timeout` | 时长 | `"60s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<loki>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<loki>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-loki-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-loki-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `urls` | 字符串的列表 | 必填 |  |
| `bearer_token_env` | 字符串 |  |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `codec` | [对象](#cfg-sync-pipelines-dead-letter-sink-loki-params-codec) |  |  |
| `encoding` | 字符串：`protobuf`、`json` | `"protobuf"` |  |
| `key_file` | 字符串 |  |  |
| `labels` | 值为字符串的映射 |  |  |
| `max_request_bytes` | 整数，≥ 0 | `1048576` |  |
| `password_env` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `structured_metadata` | 值为字符串的映射 |  |  |
| `tenant` | 字符串 |  |  |
| `tenant_field` | 字符串 |  |  |
| `timeout` | 时长 | `"60s"` |  |
| `timestamp_field` | 字符串 |  |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<loki>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<loki>.params.codec -->
<a id="cfg-sync-pipelines-dead-letter-sink-loki-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-loki-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<loki>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<loki>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-loki-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-loki-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<loki>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<loki>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-loki-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-loki-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<loki>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<loki>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-loki-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-loki-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<loki>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<loki>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-loki-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-loki-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<loki>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<loki>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-loki-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-loki-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<loki>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<loki>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-loki-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-loki-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<loki>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<loki>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-loki-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-loki-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<otlp_logs>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<otlp_logs>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-otlp-logs-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-otlp-logs-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `urls` | 字符串的列表 | 必填 |  |
| `attributes` | 值为字符串的映射 |  |  |
| `bearer_token_env` | 字符串 |  |  |
| `body` | 字符串：`line`、`row` | `"line"` |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `codec` | [对象](#cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec) |  |  |
| `compression` | 字符串：`gzip`、`none` | `"gzip"` |  |
| `encoding` | 字符串：`protobuf`、`json` | `"protobuf"` |  |
| `headers_file` | 字符串 |  |  |
| `key_file` | 字符串 |  |  |
| `max_request_bytes` | 整数，≥ 0 | `4194304` |  |
| `password_env` | 字符串 |  |  |
| `resource` | 值为字符串的映射 |  |  |
| `server_name` | 字符串 |  |  |
| `service_name` | 字符串 | `"fit"` |  |
| `severity_field` | 字符串 |  |  |
| `span_id_field` | 字符串 |  |  |
| `timeout` | 时长 | `"60s"` |  |
| `timestamp_field` | 字符串 |  |  |
| `trace_id_field` | 字符串 |  |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec -->
<a id="cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<qdrant>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<qdrant>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-qdrant-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-qdrant-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `collection` | 字符串 | 必填 | **akit：**名称在请求路径中只转义一次，因此含空格等字符的名称原样到达 Qdrant；fit 会转义两次（`a%2520b`）。 |
| `url` | 字符串 | 必填 |  |
| `api_key_env` | 字符串 |  |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `key_file` | 字符串 |  |  |
| `max_request_bytes` | 整数，≥ 0 | `8388608` |  |
| `payload` | 字符串的列表 |  |  |
| `server_name` | 字符串 |  |  |
| `timeout` | 时长 | `"30s"` |  |
| `vector_field` | 字符串 | `"embedding"` |  |
| `vector_name` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<milvus>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<milvus>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-milvus-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-milvus-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `collection` | 字符串 | 必填 |  |
| `url` | 字符串 | 必填 |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `database` | 字符串 |  |  |
| `fields` | 字符串的列表 |  |  |
| `key_file` | 字符串 |  |  |
| `max_request_bytes` | 整数，≥ 0 | `8388608` |  |
| `password_env` | 字符串 |  |  |
| `primary_key` | 字符串 | `"id"` |  |
| `server_name` | 字符串 |  |  |
| `timeout` | 时长 | `"30s"` |  |
| `token_env` | 字符串 |  |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<postgres>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<postgres>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-postgres-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-postgres-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `user` | 字符串 | 必填 |  |
| `address` | 字符串 | `"127.0.0.1:5432"` |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `channel_binding` | 字符串：`prefer`、`require`、`disable` | `"prefer"` |  |
| `checkpoint` | 字符串：`file`、`sink` | `"file"` |  |
| `checkpoint_table` | 字符串 | `"_fit_sync_checkpoints"` |  |
| `copy` | 字符串：`auto`、`always`、`never` | `"auto"` |  |
| `copy_min_rows` | 整数，≥ 0 | `100` |  |
| `database` | 字符串 |  |  |
| `key_columns` | 字符串的列表 |  |  |
| `key_file` | 字符串 |  |  |
| `max_statement_rows` | 整数，0 到 65535 | `1000` |  |
| `password_env` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `sslmode` | 字符串：`disable`、`require`、`verify-ca`、`verify-full` | `"verify-full"` |  |
| `table` | 字符串 | `"{namespace}"` |  |
| `timeout` | 时长 | `"60s"` | **akit：**每次等待服务器（包括连接）都受它限制，写入开始后超过它，批次便不再发送语句；该批次随即回滚并重试，连接能保留时保留。 |
| `transactions` | 字符串：`batch`、`source` | `"batch"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<otlp_logs>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-otlp-logs-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<nats>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<nats>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-nats-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-nats-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `servers` | 字符串的列表 | 必填 |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `codec` | [对象](#cfg-sync-pipelines-dead-letter-sink-nats-params-codec) |  |  |
| `creds_file` | 字符串 |  |  |
| `key_file` | 字符串 |  |  |
| `max_in_flight` | 整数，0 到 100000 | `256` |  |
| `mode` | 字符串：`jetstream`、`core` | `"jetstream"` |  |
| `name` | 字符串 | `"fit-sync"` | **akit：**省略时 akit 的连接名为 `akit-sync`，即 fit 的 `fit-sync` 改名（决定 037）。 |
| `nkey_file` | 字符串 |  |  |
| `password_env` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `subject` | 字符串 | `"{namespace}"` |  |
| `timeout` | 时长 | `"10s"` |  |
| `tls` | 布尔值 |  |  |
| `token_env` | 字符串 |  |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<nats>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<nats>.params.codec -->
<a id="cfg-sync-pipelines-dead-letter-sink-nats-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-nats-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<nats>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<nats>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-nats-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-nats-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<nats>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<nats>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-nats-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-nats-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<nats>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<nats>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-nats-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-nats-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<nats>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<nats>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-nats-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-nats-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<nats>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<nats>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-nats-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-nats-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<nats>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<nats>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-nats-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-nats-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<nats>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<nats>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-nats-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-nats-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<http>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<http>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-http-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-http-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `url` | 字符串 | 必填 |  |
| `bearer_token_env` | 字符串 |  |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `codec` | [对象](#cfg-sync-pipelines-dead-letter-sink-http-params-codec) |  |  |
| `content_type` | 字符串 |  |  |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
| `format` | 字符串：`ndjson`、`json` | `"ndjson"` |  |
| `headers` | 值为字符串的映射 |  |  |
| `idempotency_header` | 字符串 | `"Idempotency-Key"` |  |
| `key_file` | 字符串 |  |  |
| `max_request_bytes` | 整数，≥ 0 | `8388608` |  |
| `method` | 字符串：`POST`、`PUT` | `"POST"` |  |
| `password_env` | 字符串 |  |  |
| `server_name` | 字符串 |  |  |
| `timeout` | 时长 | `"30s"` |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<http>.params.codec`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<http>.params.codec -->
<a id="cfg-sync-pipelines-dead-letter-sink-http-params-codec"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-http-params-codec)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `module` | 字符串：`canal_json`、`csv`、`debezium`、`json`、`line`、`raw`、`ticdc_simple`、`wasm` | 必填 |  |
| `params` | 对象 |  |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<http>.params.codec<line>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<http>.params.codec<line>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-http-params-codec-line-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-http-params-codec-line-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"line"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<http>.params.codec<json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<http>.params.codec<json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-http-params-codec-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-http-params-codec-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `form` | 字符串：`plain`、`record` | `"plain"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<http>.params.codec<csv>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<http>.params.codec<csv>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-http-params-codec-csv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-http-params-codec-csv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `columns` | 字符串的列表 |  |  |
| `comma` | 字符串 | `","` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<http>.params.codec<raw>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<http>.params.codec<raw>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-http-params-codec-raw-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-http-params-codec-raw-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `field` | 字符串 | `"value"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<http>.params.codec<canal_json>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<http>.params.codec<canal_json>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-http-params-codec-canal-json-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-http-params-codec-canal-json-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<http>.params.codec<ticdc_simple>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<http>.params.codec<ticdc_simple>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-http-params-codec-ticdc-simple-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-http-params-codec-ticdc-simple-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.sink<http>.params.codec<wasm>.params`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.sink<http>.params.codec<wasm>.params -->
<a id="cfg-sync-pipelines-dead-letter-sink-http-params-codec-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-sink-http-params-codec-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `config` | 字符串 |  |  |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_output_bytes` | 整数，≥ 0 | `16777216` |  |
| `timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].dead_letter.batch`

<!-- BEGIN GENERATED: sync.pipelines[].dead_letter.batch -->
<a id="cfg-sync-pipelines-dead-letter-batch"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-dead-letter-batch)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `max_bytes` | 整数，≥ 0 | `4194304` |  |
| `max_records` | 整数，≥ 0 | `500` |  |
| `max_wait` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].queue`

<!-- BEGIN GENERATED: sync.pipelines[].queue -->
<a id="cfg-sync-pipelines-queue"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-queue)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `max_bytes` | 整数，≥ 0 | `67108864` |  |
| `max_records` | 整数，≥ 0 | `10000` |  |
<!-- END GENERATED -->

### `sync.pipelines[].retry`

<!-- BEGIN GENERATED: sync.pipelines[].retry -->
<a id="cfg-sync-pipelines-retry"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-retry)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `backoff` | 时长 | `"200ms"` |  |
| `max_attempts` | 整数，0 到 1000 | `5` |  |
| `max_backoff` | 时长 | `"30s"` |  |
<!-- END GENERATED -->

### `sync.pipelines[].job`

<!-- BEGIN GENERATED: sync.pipelines[].job -->
<a id="cfg-sync-pipelines-job"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-sync-pipelines-job)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `max_parallel` | 整数，0 到 256 | `4` |  |
| `schedule` | 字符串 |  |  |
| `time_zone` | 字符串 | `"UTC"` |  |
<!-- END GENERATED -->

## 处理器

路由的 `handler` 应答其请求：下列之一，由 `module` 指定，带有其 `params`。以 `akit build` 编入 akit 的其他 crate 的模块
（[模块](../modules.zh-CN.md)）以同样方式指定，其参数由模块自己检查。

<!-- BEGIN GENERATED: modules:routes[].handler -->
| 模块 | 状态 |
| --- | --- |
| `bt_publish` | 已支持：[参数](#cfg-routes-handler-bt-publish-params) |
| `bt_stream` | 已支持：[参数](#cfg-routes-handler-bt-stream-params) |
| `bt_tracker` | 已支持：[参数](#cfg-routes-handler-bt-tracker-params) |
| `fastcgi` | 已支持：[参数](#cfg-routes-handler-fastcgi-params) |
| `forward_proxy` | 已支持：[参数](#cfg-routes-handler-forward-proxy-params) |
| `hls` | 已支持：[参数](#cfg-routes-handler-hls-params) |
| `httpflv` | 已支持：[参数](#cfg-routes-handler-httpflv-params) |
| `media_pages` | 已支持：[参数](#cfg-routes-handler-media-pages-params) |
| `media_tokens` | 已支持：[参数](#cfg-routes-handler-media-tokens-params) |
| `proxy` | 已支持：[参数](#cfg-routes-handler-proxy-params) |
| `respond` | 已支持：[参数](#cfg-routes-handler-respond-params) |
| `static` | 已支持：[参数](#cfg-routes-handler-static-params) |
| `stream_whep` | 已支持：[参数](#cfg-routes-handler-stream-whep-params) |
| `stream_whip` | 已支持：[参数](#cfg-routes-handler-stream-whip-params) |
| `sync_ingest` | 已支持：[参数](#cfg-routes-handler-sync-ingest-params) |
| `vod` | 已支持：[参数](#cfg-routes-handler-vod-params) |
| `webdav` | 已支持：[参数](#cfg-routes-handler-webdav-params) |
| `webrtc_proxy` | 已支持：[参数](#cfg-routes-handler-webrtc-proxy-params) |
| `websockify` | 已支持：[参数](#cfg-routes-handler-websockify-params) |
| `whep` | 已支持：[参数](#cfg-routes-handler-whep-params) |
| `whip` | 已支持：[参数](#cfg-routes-handler-whip-params) |
<!-- END GENERATED -->

### `respond`

固定的应答：健康检查、维护页面、其他路由都不接受的请求的 404。

```fit
listener web :8080

route {
	match { path /health }
	handler respond { status 200; body ok; headers { Cache-Control no-store } }
}
```

<!-- BEGIN GENERATED: routes[].handler<respond>.params -->
<a id="cfg-routes-handler-respond-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-respond-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `body` | 字符串 |  |  |
| `headers` | 值为字符串的映射 |  |  |
| `status` | 整数，100 到 599 | `200` |  |
<!-- END GENERATED -->

### `static`

从 `root` 提供文件，小文件从内存提供，支持条件请求和范围请求、目录列表（`browse`）、预压缩的文件、保存在内存中的文件的压缩
副本，以及用于单页应用的 `try_files`。文件在 akio 的文件池上打开和读取，从不在 I/O 线程上。路径中有以点开头的段
（`/.git/config`、`/.env`）答 404，`/.well-known/` 除外；`dotfiles: allow` 提供这些文件。详见[静态文件指南](../guides/static-files.zh-CN.md)。

请求不能指向 `root` 之外的文件（含 `..` 段、NUL 或反斜杠的路径答 400），但 `root` 下的符号链接无论指向何处都会被跟随，与 fit
相同：能在根目录下创建链接的人决定它提供什么。让根目录只由发布者可写，除非确有需要，不要在其中放链接
（[威胁模型，L7](../security/threat-model.zh-CN.md#已知的局限)）。

```fit
route {
	match { host example.com }
	handler static {
		root public
		try_files {path} {path}/ /index.html
		precompressed br gzip
		compress zstd br gzip
	}
}
```

<!-- BEGIN GENERATED: routes[].handler<static>.params -->
<a id="cfg-routes-handler-static-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-static-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `root` | 字符串 | 必填 |  |
| `browse` | 布尔值 |  |  |
| `browse_max_entries` | 整数，≥ 0 | `10000` |  |
| `check_interval` | 时长 | `"5s"` |  |
| `compress` | 字符串：`zstd`、`br`、`gzip`的列表 |  |  |
| `default_type` | 字符串 |  |  |
| `disk_io` | 字符串：`pool`、`auto` | `"pool"` | **akit：**只接受 `pool`：akit 只在 akio 的文件池上访问磁盘，从不在 I/O 线程上，`auto` 按“尚不支持”拒绝。 |
| `dotfiles` | 字符串：`deny`、`allow` | `"deny"` |  |
| `index` | 字符串的列表 | `["index.html"]` |  |
| `max_cache_bytes` | 整数，≥ 0 | `67108864` |  |
| `max_file_bytes` | 整数，≥ 0 | `1048576` |  |
| `max_ranges` | 整数，≥ 0 |  |  |
| `precompressed` | 字符串：`br`、`zstd`、`gzip`的列表 |  |  |
| `strip_prefix` | 字符串 |  |  |
| `try_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `proxy`

按名称代理到一个[上游](#上游)；或以 `upstreams` 按权重把请求分给多个上游，如金丝雀发布。`failover` 指定在第一个上游没有可用
地址时接手的上游，`mirror` 把一部分请求复制到别处（只复制请求体完整到达的请求，同时至多 256 个，从不等待其结果），`retry` 在
预算内重发失败的请求。请求体和响应体双向流式转发，背压联动；WebSocket（HTTP/1.1 升级以及 HTTP/2、HTTP/3 的扩展 CONNECT）和
gRPC 调用也同样代理。客户端离开时，发往上游的请求随即放弃。详见[反向代理指南](../guides/reverse-proxy.zh-CN.md)。

```fit
upstream app 10.0.0.1:8080
upstream app-canary 10.0.0.2:8080
upstream app-backup 10.0.0.3:8080

route {
	match { host example.com; path /api/* }
	handler proxy {
		upstreams { upstream app; weight 95 }
		upstreams { upstream app-canary; weight 5 }
		failover app-backup
		host_header api.internal
		retry { attempts 2; statuses 502 503 }
		timeout 30s
	}
}
```

<!-- BEGIN GENERATED: routes[].handler<proxy>.params -->
<a id="cfg-routes-handler-proxy-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-proxy-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `failover` | 字符串 |  |  |
| `host_header` | 字符串 |  |  |
| `mirror` | [对象](#cfg-routes-handler-proxy-params-mirror) |  |  |
| `retry` | [对象](#cfg-routes-handler-proxy-params-retry) |  |  |
| `splice_uploads` | 布尔值 | `true` | **尚不支持**（not supported yet）：按名称拒绝。**akit：**暂无计划：`splice(2)` 需要 `unsafe` 或 akio 的 API。 |
| `timeout` | 时长 |  |  |
| `trusted_proxies` | 字符串的列表 |  |  |
| `tunnel_idle_timeout` | 时长 | `"10m"` |  |
| `upstream` | 字符串 |  |  |
| `upstreams` | [对象](#cfg-routes-handler-proxy-params-upstreams)的列表 |  |  |
<!-- END GENERATED -->

#### `proxy` 的 `upstreams[]`

<!-- BEGIN GENERATED: routes[].handler<proxy>.params.upstreams[] -->
<a id="cfg-routes-handler-proxy-params-upstreams"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-proxy-params-upstreams)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `upstream` | 字符串 | 必填 |  |
| `weight` | 整数，1 到 1000 | 必填 |  |
<!-- END GENERATED -->

#### `proxy` 的 `mirror`

<!-- BEGIN GENERATED: routes[].handler<proxy>.params.mirror -->
<a id="cfg-routes-handler-proxy-params-mirror"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-proxy-params-mirror)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `upstream` | 字符串 | 必填 |  |
| `percent` | 数，0 到 100 | `100` |  |
<!-- END GENERATED -->

#### `proxy` 的 `retry`

<!-- BEGIN GENERATED: routes[].handler<proxy>.params.retry -->
<a id="cfg-routes-handler-proxy-params-retry"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-proxy-params-retry)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `attempts` | 整数，1 到 10 | `2` |  |
| `budget_min_per_second` | 数，≥ 0 | `10` |  |
| `budget_ratio` | 数，0 到 1 | `0.2` |  |
| `statuses` | 整数的列表 |  |  |
<!-- END GENERATED -->

### `bt_publish`

[`bittorrent.client`](#cfg-bittorrent-client) 的发布条目：路径最后一段为空或为 `index.json` 的请求得到其 JSON
索引（每个种子带有相对于索引的 `torrent_url` 和 `magnet_url`），`<id>.torrent` 得到 .torrent 文件，`<id>.magnet`
得到文本形式的磁力链接；其他路径 404，GET 和 HEAD 之外的方法 405，没有客户端运行时 503。`publish` 指定提供的
条目名，省略时提供全部条目。

```fit
listener web :8080

route torrents { match { path /torrents/* }; handler bt_publish { publish releases } }
```

<!-- BEGIN GENERATED: routes[].handler<bt_publish>.params -->
<a id="cfg-routes-handler-bt-publish-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-bt-publish-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `publish` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `bt_stream`

[`bittorrent.client`](#cfg-bittorrent-client) 的种子中的一个文件，在下载时以 Range 提供，使浏览器或播放器
边下载边播放（I155）：`<prefix><info hash>/<file path>`（种子中列出的路径，名称在前）、`<prefix><info hash>/<file index>`，
或表示种子最大文件的 `<prefix><info hash>/`。范围所需的分片先于其他分片请求，其后的 `readahead_bytes` 紧随其后，
一次读取最多等待 `read_timeout`：正文开始前为 504，开始后截断正文。开启 `magnet`（需要 `auth`，即其在
`bt/<info hash>` 上的 `publish`）时，`magnet` 查询参数为路径中种子的磁力链接的 URL 会临时添加该种子：它只下载
所播放的文件，`max_temporary` 和 `max_temporary_bytes` 限制此类种子，最后一个流结束 `temporary_ttl` 后连同其数据
一起删除。客户端未运行或超过 `max_streams` 时为 503。

```fit
listener web :8080
media_auth site { public play; tokens studio { token 0123456789abcdef-studio; publish bt/* } }

route films { match { path /bt/* }; handler bt_stream { auth site; magnet true } }
```

<!-- BEGIN GENERATED: routes[].handler<bt_stream>.params -->
<a id="cfg-routes-handler-bt-stream-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-bt-stream-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `auth` | 字符串 |  |  |
| `cache_control` | 字符串 |  |  |
| `cors` | 字符串 |  |  |
| `info_timeout` | 时长 | `"60s"` |  |
| `magnet` | 布尔值 |  |  |
| `max_streams` | 整数，≥ 0 | `32` |  |
| `max_temporary` | 整数，≥ 0 | `4` |  |
| `max_temporary_bytes` | 整数，≥ 0 | `17179869184` |  |
| `prefix` | 字符串 | `"/bt/"` |  |
| `read_timeout` | 时长 | `"60s"` |  |
| `readahead_bytes` | 整数，≥ 0 | `8388608` |  |
| `temporary_ttl` | 时长 | `"10m"` |  |
<!-- END GENERATED -->

### `bt_tracker`

[`bittorrent.tracker`](#cfg-bittorrent-tracker) 角色的 HTTP announce 和 scrape（BEP 3、23、7 和 48）：
路径最后一段以 `announce` 开头的请求是 announce，以 `scrape` 开头的是 scrape，前面是什么都可以，因此
`/announce` 和 `/tracker/announce` 都可用；其他路径得到 404。拒绝（不在允许列表中的种子、被 tracker 的
`access` 拒绝的客户端、已满的存储）以 200 和 failure reason 应答，如 BEP 3 所述；角色未运行时 503。它
没有参数：由路由的匹配决定 tracker 在哪里，路由的监听器、TLS 和中间件与其他处理器一样适用。

```fit
listener web :8080

route tracker { match { path /tracker/* }; handler bt_tracker }
```

<a id="cfg-routes-handler-bt-tracker-params"></a>

### `sync_ingest`

把发到其路由的请求体交给它指定的[同步](#同步)管道的 `http` 源（I178）：JSON（一个对象、一个对象数组，或多个，
即 NDJSON），或源的 `codec` 的格式，变成记录；只有管道的每个 sink 都确认了这些记录，请求才以 200 和
`{"records": n}` 应答。管道未运行、源的待处理请求或字节已满、或等待超过 `timeout` 时，以 503 和
`Retry-After` 应答，因此一个反复重发直到得到 200 的客户端不会丢失任何东西；超过 `max_body_bytes` 时 413，
源不读的 `Content-Type` 时 415，读不了的请求体时 400（其中什么都不写入），`POST` 以外的方法时 405。请求体
随到随读，不占住 I/O 线程；路由的中间件（认证、上限）与其他处理器一样适用。

```fit
listener web :8080

route ingest { match { path /ingest }; handler sync_ingest { pipeline events; timeout 10s } }
```

<!-- BEGIN GENERATED: routes[].handler<sync_ingest>.params -->
<a id="cfg-routes-handler-sync-ingest-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-sync-ingest-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `pipeline` | 字符串 | 必填 |  |
| `max_body_bytes` | 整数，0 到 1073741824 | `8388608` |  |
| `retry_after` | 时长 | `"1s"` |  |
| `timeout` | 时长 | `"30s"` |  |
<!-- END GENERATED -->

### `fastcgi`

经 TCP 或 Unix 套接字，通过有界的连接池，从 FastCGI 应用（如 PHP-FPM）获取应答，请求体和响应体双向流式转发。`try_files`
把不对应脚本的路径交给前端控制器，这是大多数 PHP 框架需要的。路径中有以点开头的段的脚本不运行，答 404；`dotfiles: allow`
运行它。

```fit
route {
	match { host example.com }
	handler fastcgi {
		address unix//run/php/php-fpm.sock
		root /var/www/app/public
		try_files {path} {path}/index.php /index.php
	}
}
```

<!-- BEGIN GENERATED: routes[].handler<fastcgi>.params -->
<a id="cfg-routes-handler-fastcgi-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-fastcgi-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | 必填 |  |
| `root` | 字符串 | 必填 |  |
| `connect_timeout` | 时长 | `"5s"` |  |
| `dotfiles` | 字符串：`deny`、`allow` | `"deny"` |  |
| `env` | 值为字符串的映射 |  |  |
| `idle_timeout` | 时长 | `"60s"` |  |
| `index` | 字符串 | `"index.php"` |  |
| `max_conns` | 整数，≥ 0 | `64` |  |
| `max_header_bytes` | 整数，≥ 0 | `65536` |  |
| `max_idle_conns` | 整数，≥ 0 | `16` |  |
| `max_pending` | 整数，≥ 0 | `1024` |  |
| `response_header_timeout` | 时长 | `"60s"` |  |
| `response_idle_timeout` | 时长 | `"60s"` |  |
| `split_path` | 字符串的列表 | `[".php"]` |  |
| `timeout` | 时长 | `"10m"` |  |
| `try_files` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `webdav`

经 WebDAV（RFC 4918 的 1、2 类）提供目录，供 Finder、Windows 资源管理器、davfs2、rclone 等使用，同 fit 的 `webdav`
处理器，磁盘工作在有界线程池上；见 [WebDAV 指南](../guides/webdav.zh-CN.md)。设置 `library` 时，以只读方式提供媒体库，代替 `root`。

<!-- BEGIN GENERATED: routes[].handler<webdav>.params -->
<a id="cfg-routes-handler-webdav-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-webdav-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `allow_propfind_infinity` | 布尔值 |  |  |
| `browse` | 布尔值 | `true` |  |
| `disk_io_timeout` | 时长 | `"30s"` |  |
| `dotfiles` | 字符串：`allow`、`deny` | `"allow"` |  |
| `library` | 字符串 |  |  |
| `max_lock_timeout` | 时长 | `"1h"` |  |
| `max_locks` | 整数，≥ 0 | `10000` |  |
| `max_propfind_responses` | 整数，≥ 0 | `100000` |  |
| `max_upload_bytes` | 整数，≥ 0 |  |  |
| `max_xml_bytes` | 整数，≥ 0 | `1048576` |  |
| `prefix` | 字符串 |  |  |
| `read_only` | 布尔值 |  |  |
| `read_only_users` | 字符串的列表 |  |  |
| `root` | 字符串 |  |  |
| `shared_locks` | [对象](#cfg-routes-handler-webdav-params-shared-locks) |  |  |
| `user_dirs` | 布尔值 |  |  |
| `write_users` | 字符串的列表 |  |  |
<!-- END GENERATED -->

`shared_locks`：

<!-- BEGIN GENERATED: routes[].handler<webdav>.params.shared_locks -->
<a id="cfg-routes-handler-webdav-params-shared-locks"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-webdav-params-shared-locks)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `redis` | [对象](#cfg-routes-handler-webdav-params-shared-locks-redis) | 必填 |  |
| `name` | 字符串 |  |  |
| `prefix` | 字符串 | `"fit/webdav/"` |  |
| `request_timeout` | 时长 | `"2s"` |  |
<!-- END GENERATED -->

`shared_locks.redis`：

<!-- BEGIN GENERATED: routes[].handler<webdav>.params.shared_locks.redis -->
<a id="cfg-routes-handler-webdav-params-shared-locks-redis"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-webdav-params-shared-locks-redis)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 | `"127.0.0.1:6379"` |  |
| `ca_file` | 字符串 |  |  |
| `cert_file` | 字符串 |  |  |
| `db` | 整数，≥ 0 |  |  |
| `key_file` | 字符串 |  |  |
| `password_file` | 字符串 |  |  |
| `tls` | 布尔值 |  |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

### `websockify`

将 WebSocket 桥接到 TCP 服务（如 noVNC、Web 终端、游戏客户端），支持 `binary`（默认）和 `base64` 子协议。目标由
`address`、命名 `upstream` 或按 `token_param` 查询参数选择的 `tokens` 映射决定。

<!-- BEGIN GENERATED: routes[].handler<websockify>.params -->
<a id="cfg-routes-handler-websockify-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-websockify-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `address` | 字符串 |  |  |
| `connect_timeout` | 时长 | `"10s"` |  |
| `idle_timeout` | 时长 | `"10m"` |  |
| `max_conns` | 整数，≥ 0 | `1024` |  |
| `max_frame_bytes` | 整数，0 到 67108864 | `1048576` |  |
| `name` | 字符串 |  |  |
| `origins` | 字符串的列表 |  |  |
| `token_param` | 字符串 | `"token"` |  |
| `tokens` | 值为字符串的映射 |  |  |
| `upstream` | 字符串 |  |  |
<!-- END GENERATED -->

### `forward_proxy`

为 `clients` 列出的客户端提供 HTTP CONNECT 代理，目的地由 `allow` 和 `deny` 决定；监听器的 [`socks`](#cfg-listeners-socks)
以 SOCKS 做同样的事。除非 `allow` 指明，环回、链路本地（包括 `169.254.169.254`）、未指定和组播地址以及本机地址都被拒绝；
主机名按其连接到的地址判断，在发送任何内容之前。

代理本身没有认证（不看 `Proxy-Authorization`，SOCKS5 不协商认证方法）：谁能使用它只由 `clients` 决定，所以只列出应当使用它的
主机。与 fit 相同，私有网段（`10.0.0.0/8`、`172.16.0.0/12`、`192.168.0.0/16`、`100.64.0.0/10`、`fc00::/7`）除非
`deny` 列出，否则都可到达：客户端来自外部的代理应拒绝内网，如
`deny 10.0.0.0/8 172.16.0.0/12 192.168.0.0/16 100.64.0.0/10 fc00::/7`
（[威胁模型，L6](../security/threat-model.zh-CN.md#已知的局限)）。

```fit
listener web :8080

route {
	match { method CONNECT }
	handler forward_proxy { clients 10.0.0.0/8; allow *.example.com; ports 443 }
}
```

<!-- BEGIN GENERATED: routes[].handler<forward_proxy>.params -->
<a id="cfg-routes-handler-forward-proxy-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-forward-proxy-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `clients` | 字符串的列表 | 必填 |  |
| `allow` | 字符串的列表 |  |  |
| `connect_timeout` | 时长 | `"10s"` |  |
| `deny` | 字符串的列表 |  |  |
| `idle_timeout` | 时长 | `"5m"` |  |
| `ports` | 整数的列表 |  |  |
<!-- END GENERATED -->

### `whip`

按名称把以 WHIP（RFC 9725）发布的 WebRTC 流接入 akit 的媒体服务器 `webrtc.media`：名称为 `stream`，或 POST 路径的
最后一段。`akit run` 提供它（I113），POST 的凭据由 `media_auth` 策略 `auth` 检查（publish，I126）。

<!-- BEGIN GENERATED: routes[].handler<whip>.params -->
<a id="cfg-routes-handler-whip-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-whip-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `auth` | 字符串 |  |  |
| `stream` | 字符串 |  |  |
<!-- END GENERATED -->

### `whep`

按名称以 WHEP 把 `webrtc.media` 的流播放给观看者，名称同 `whip`；`auth` 检查 play（I126）。

<!-- BEGIN GENERATED: routes[].handler<whep>.params -->
<a id="cfg-routes-handler-whep-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-whep-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `auth` | 字符串 |  |  |
| `stream` | 字符串 |  |  |
<!-- END GENERATED -->

### `webrtc_proxy`

把 WHIP 和 WHEP 交给某个 upstream 的媒体服务器，并经 `webrtc.proxy` 的单个 UDP 端口中继其 peer 的媒体。`akit run` 提供它
（I114）；offer 在媒体服务器看到之前由 `auth` 和 `action` 检查（I126）。

<!-- BEGIN GENERATED: routes[].handler<webrtc_proxy>.params -->
<a id="cfg-routes-handler-webrtc-proxy-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-webrtc-proxy-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `upstream` | 字符串 | 必填 |  |
| `action` | 字符串：`publish`、`play` |  |  |
| `auth` | 字符串 |  |  |
| `max_sdp_bytes` | 整数，≥ 0 | `32768` |  |
| `media_addrs` | 值为字符串的映射 |  |  |
| `timeout` | 时长 | `"10s"` |  |
<!-- END GENERATED -->

### `media_tokens`

网站后端调用的路由，位于对其进行认证的中间件（`jwt`、`basic_auth`、`forward_auth`，或不带 `optional` 的 `client_cert`）之后，
用于批量签发 `media_auth` token（`POST <prefix>`，`key` 指定策略密钥环中的一个密钥），以及撤销策略的密钥、某一个密钥或全部
密钥所签发的 token（`POST <prefix>/revoke`），撤销前先把新密钥写入其 `secret_file`（I143）。策略需要 `secret_file`，或每个密钥都
有 `secret_file` 的密钥环。自 I144 起它也为有 `url_signing` 的策略签发播放 URL（`POST <prefix>/urls`，配合 `url_base` 和 `url_prefixes`）。

```fit
listener web :8080
media_auth site { keys { key a; secret_file /etc/akit/media-a }; keys { key b; secret_file /etc/akit/media-b } }

route tokens {
	match { path /media-tokens /media-tokens/* }
	middleware basic_auth { users { username api; password_hash "$2y$04$n.ddWQ.hfkNRsx7o3Y1w3eongqIP2oVF8Ka9OEQQwsoVnWY6O.jlW" } }
	handler media_tokens { auth site; prefixes mtg-; max_ttl 2h }
}
```

<!-- BEGIN GENERATED: routes[].handler<media_tokens>.params -->
<a id="cfg-routes-handler-media-tokens-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-media-tokens-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `auth` | 字符串 |  |  |
| `max_body_bytes` | 整数，256 到 1048576 | `65536` |  |
| `max_tokens` | 整数，1 到 1000 | `100` |  |
| `max_ttl` | 时长 | `"24h"` |  |
| `prefix` | 字符串 | `"/media-tokens"` |  |
| `prefixes` | 字符串的列表 |  |  |
| `revoke_timeout` | 时长 | `"10s"` |  |
| `url_base` | 字符串 |  |  |
| `url_prefixes` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `vod`

以 HLS 点播媒体库的条目（I142）：`/vod/films/films/bbb/index.m3u8` 是媒体库 `films` 中条目 `films/bbb` 的多码率播放列表；
其各版本的 fMP4 或 MPEG-TS 分片的媒体播放列表（由 akio-media 的规划器在 `segment_duration` 附近的关键帧处切分）、初始化段、
WebVTT 字幕、海报，以及按范围提供的文件本身。设置 `encrypt`（I147）时，其分片以媒体库 secret 派生的条目密钥做 AES-128 加密，
与 fit 逐字节一致，密钥以 `aes.key` 提供。

```fit
listener web :8080
media_library films { roots /srv/media/films }

route vod { match { path /vod/* }; handler vod { library films } }
```

<!-- BEGIN GENERATED: routes[].handler<vod>.params -->
<a id="cfg-routes-handler-vod-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-vod-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `library` | 字符串 | 必填 |  |
| `auth` | 字符串 |  |  |
| `cache_control` | 字符串 |  |  |
| `container` | 字符串：`fmp4`、`ts` | `"fmp4"` |  |
| `cors` | 字符串 |  |  |
| `encrypt` | 布尔值 |  | **akit：**由 `akit run` 运行（I147）：同一媒体库名和 secret 下，密钥和 IV 与 fit 逐字节一致，从 fit 取得的密钥能解密 akit 的分片，反之亦然。分片的 ETag 带有密钥的 ID，新的 secret 产生新的 ETag（决定 043）。 |
| `max_cache_bytes` | 整数，≥ 0 | `268435456` | **akit：**正在构建的内容不占用它：构建受媒体库文件池和 `max_segment_bytes` 限制，构建完成后才接纳（待审决定第 90 行）。 |
| `max_segment_bytes` | 整数，≥ 0 | `33554432` | **akit：**样本超过它的分片回答 500，而不是在更早的关键帧处切分，因为 akio-media 的规划器只按时间切分（待审决定第 90 行）。 |
| `prefix` | 字符串 |  |  |
| `segment_duration` | 时长 | `"4s"` | **akit：**akit 用 akio-media 的规划器切分：分片从距上一分片起点至少这么久的第一个关键帧开始（ffmpeg 的 `-hls_time`），而 fit 在最接近的关键帧处切分；最后一个分片随文件中最晚结束的轨道结束（待审决定第 90 行）。 |
| `timeout` | 时长 | `"30s"` | **akit：**在 akio 为处理器提供定时器（akio A296）之前，由 akit-media 自己的一个线程计时。 |
<!-- END GENERATED -->

### `httpflv`

以 HTTP-FLV 播放流媒体角色的流，收到 WebSocket 升级时以 WebSocket-FLV 播放：`/live/cam.flv` 播放 `live/cam`。播放器的凭据
（bearer token、Basic、`?token=` 或 cookie `akit_media_token`）由 `auth` 检查；角色未运行时答复 503（I123）。

```fit
listener web :8080
media_auth live { public play }

route flv { match { path /live/* }; handler httpflv { auth live; cors * } }
```

<!-- BEGIN GENERATED: routes[].handler<httpflv>.params -->
<a id="cfg-routes-handler-httpflv-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-httpflv-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `auth` | 字符串 |  |  |
| `cors` | 字符串 |  |  |
| `prefix` | 字符串 |  |  |
| `wait` | 时长 |  |  |
<!-- END GENERATED -->

### `hls`

通过 HLS 播放流媒体角色的流：配合 `prefix /hls/` 时为 `/hls/live/cam/index.m3u8`，fMP4 或 MPEG-TS 分片（`format`，另一种用
`?format=`），配合 `part_duration` 为低延迟 HLS。带 `?token=` 获取的播放列表也会给其中列出的每一项带上 token（I123）。

```fit
listener web :8080
media_auth live { public play }

route hls { match { path /hls/* }; handler hls { prefix /hls/; auth live } }
```

<!-- BEGIN GENERATED: routes[].handler<hls>.params -->
<a id="cfg-routes-handler-hls-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-hls-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `auth` | 字符串 |  |  |
| `cors` | 字符串 |  |  |
| `format` | 字符串：`fmp4`、`ts` |  |  |
| `idle_timeout` | 时长 | `"30s"` |  |
| `max_bytes` | 整数，≥ 0 | `33554432` |  |
| `part_duration` | 时长 |  |  |
| `play_wait` | 时长 |  |  |
| `playlist_size` | 整数，0 到 100 | `6` |  |
| `prefix` | 字符串 |  |  |
| `target_duration` | 时长 | `"2s"` |  |
<!-- END GENERATED -->

### `stream_whip`

把以 WHIP（RFC 9725）推送的 WebRTC 流收进流媒体角色的 hub，再经各协议播放：向 `/whip/live/cam` POST 一个 offer
即推流 `live/cam`，其凭据由 `auth` 检查（publish）。答复的 `Location` 是 POST 的路径加上会话 ID，该地址无需凭据即可接受
PATCH（trickle ICE）和 DELETE；路由也必须匹配它。需要 `streaming.webrtc`，没有时答复 503（I124）。

```fit
listener web :8080
media_auth live { public play; tokens studio { token 0123456789abcdef-studio; publish live/* } }
streaming { webrtc { listen :8188 } }

route whip { match { path /whip/* }; handler stream_whip { auth live } }
```

<!-- BEGIN GENERATED: routes[].handler<stream_whip>.params -->
<a id="cfg-routes-handler-stream-whip-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-stream-whip-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `auth` | 字符串 |  |  |
| `prefix` | 字符串 |  |  |
| `stream` | 字符串 |  |  |
<!-- END GENERATED -->

### `stream_whep`

以 WHEP 把流媒体角色的流播放给 WebRTC 观众，无论它们经哪种协议推送：向 `/whep/live/cam` POST 一个 offer 即播放
`live/cam`（H.264、H.265、VP8、VP9、AV1、Opus 和 G.711；不发送 AAC），其凭据由 `auth` 检查（play），与
`stream_whip` 相同（I124）。

```fit
listener web :8080
media_auth live { public play }
streaming { webrtc { listen :8188 } }

route whep { match { path /whep/* }; handler stream_whep { auth live } }
```

<!-- BEGIN GENERATED: routes[].handler<stream_whep>.params -->
<a id="cfg-routes-handler-stream-whep-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-stream-whep-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `auth` | 字符串 |  |  |
| `prefix` | 字符串 |  |  |
| `stream` | 字符串 |  |  |
<!-- END GENERATED -->

### `media_pages`

位于 `prefix` 之下的 akit 媒体页面（I125）：带登录的首页、房间通话，以及基于 WHIP 和 WHEP 的推流和播放页面（`whip` 和
`whep`，WebRTC 线的或流媒体角色的），内置于二进制中，为改名后的 fit 页面（决定 037）。其后是基于 `auth` 策略用户的登录，答复
策略签名的 token，并同时设为 HttpOnly cookie `akit_media_token`；以及房间 API，通话成员通过它告知麦克风和摄像头的开关、以
Server-Sent Events 跟随房间并在其聊天中交流。设置 `libraries` 和 `channels`（I148）时，片库页面列出观众可播放的媒体库条目和流媒体
角色的频道，播放器页面用 hls.js 播放它们，播放地址按策略的 `url_signing` 为观众签名（[媒体库指南](../guides/media-library.zh-CN.md)）。

```fit
listener web :8080
media_auth live { users ann { password ann-password; publish room1-*; play room1-* } }

route media { match { path /media /media/* }; handler media_pages { auth live; login true } }
```

<!-- BEGIN GENERATED: routes[].handler<media_pages>.params -->
<a id="cfg-routes-handler-media-pages-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-media-pages-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `auth` | 字符串 |  |  |
| `cam_default` | 布尔值 |  |  |
| `channels` | 布尔值 |  |  |
| `chat` | 布尔值 | `true` |  |
| `hls` | 字符串 |  |  |
| `ice_servers` | [对象](#cfg-routes-handler-media-pages-params-ice-servers)的列表 |  |  |
| `libraries` | 字符串的列表 |  |  |
| `links` | [对象](#cfg-routes-handler-media-pages-params-links)的列表 |  |  |
| `login` | 布尔值 |  | **akit：**cookie 为 `akit_media_token`（决定 037）；页面在 `X-Akit-Member` 和 `X-Akit-Room-Key` 中发送其聊天成员。 |
| `max_file_bytes` | 整数，1024 到 33554432 | `5242880` | **akit：**文件的请求体由监听器在其 `max_body_bytes` 之内整体读入后才检查成员，而 fit 在读取请求体之前就检查成员并预留字节：超过监听器 `max_body_bytes` 的文件由监听器答复 413。 |
| `max_members` | 整数，1 到 256 | `16` |  |
| `max_message_bytes` | 整数，256 到 65536 | `1024` |  |
| `max_rooms` | 整数，≥ 1 | `64` |  |
| `member_ttl` | 时长 | `"30s"` |  |
| `mic_default` | 布尔值 |  |  |
| `pages` | 布尔值 | `true` |  |
| `prefix` | 字符串 | `"/media"` |  |
| `stall_timeout` | 时长 | `"30s"` | **akit：**重载保留房间及其事件流，它们在新配置下继续：akit 不像 fit 那样排空它们。 |
| `title` | 字符串 |  | **akit：**未设置时为 `akit media`（决定 037）。 |
| `vod` | 字符串 | `"/vod/{library}/{id}/index.m3u8"` |  |
| `whep` | 字符串 | `"/whep/{stream}"` |  |
| `whip` | 字符串 | `"/whip/{stream}"` |  |
<!-- END GENERATED -->

<!-- BEGIN GENERATED: routes[].handler<media_pages>.params.links[] -->
<a id="cfg-routes-handler-media-pages-params-links"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-media-pages-params-links)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `name` | 字符串 | 必填 |  |
| `url` | 字符串 | 必填 |  |
<!-- END GENERATED -->

<!-- BEGIN GENERATED: routes[].handler<media_pages>.params.ice_servers[] -->
<a id="cfg-routes-handler-media-pages-params-ice-servers"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-handler-media-pages-params-ice-servers)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `urls` | 字符串的列表 | 必填 |  |
| `credential` | 字符串 |  |  |
| `username` | 字符串 |  |  |
<!-- END GENERATED -->

## 中间件

路由的 `middleware` 是下列模块的列表，每个由 `module` 指定，带有其 `params`；请求在到达处理器前按顺序经过它们，中间件也可以
自己应答，例如认证拒绝时。每条路由的中间件链在加载配置时构建。

<!-- BEGIN GENERATED: modules:routes[].middleware[] -->
| 模块 | 状态 |
| --- | --- |
| `basic_auth` | 已支持：[参数](#cfg-routes-middleware-basic-auth-params) |
| `body_limit` | 已支持：[参数](#cfg-routes-middleware-body-limit-params) |
| `cache` | 已支持：[参数](#cfg-routes-middleware-cache-params) |
| `circuit_breaker` | 已支持：[参数](#cfg-routes-middleware-circuit-breaker-params) |
| `client_cert` | 已支持：[参数](#cfg-routes-middleware-client-cert-params) |
| `compress` | 已支持：[参数](#cfg-routes-middleware-compress-params) |
| `concurrency_limit` | 已支持：[参数](#cfg-routes-middleware-concurrency-limit-params) |
| `forward_auth` | 已支持：[参数](#cfg-routes-middleware-forward-auth-params) |
| `headers` | 已支持：[参数](#cfg-routes-middleware-headers-params) |
| `jwt` | 已支持：[参数](#cfg-routes-middleware-jwt-params) |
| `rate_limit` | 已支持：[参数](#cfg-routes-middleware-rate-limit-params) |
| `redirect` | 已支持：[参数](#cfg-routes-middleware-redirect-params) |
| `rewrite` | 已支持：[参数](#cfg-routes-middleware-rewrite-params) |
| `wasm` | 已支持：[参数](#cfg-routes-middleware-wasm-params) |
<!-- END GENERATED -->

### `basic_auth`

要求用户名和密码，在 akio 的线程池上（从不在 I/O 线程上）对照 bcrypt 哈希（`htpasswd -B` 可以生成）检查。

```fit
route {
	match { host example.com; path /admin/* }
	middleware basic_auth {
		realm admin
		users {
			username alice
			password_hash $2a$14$Zkx19XLiW6VYouLHR5NmfOFU0z2GTNmpkT/5qqR7hx4IjWJPDhjvG
		}
		user_header X-User
	}
	handler respond { body hello }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<basic_auth>.params -->
<a id="cfg-routes-middleware-basic-auth-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-middleware-basic-auth-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `users` | [对象](#cfg-routes-middleware-basic-auth-params-users)的列表 | 必填 |  |
| `forward_authorization` | 布尔值 |  |  |
| `realm` | 字符串 | `"akit"` | **akit：**fit 的默认值是 `fit`，已改名（决定 037）。 |
| `user_header` | 字符串 |  |  |
<!-- END GENERATED -->

#### `basic_auth` 的 `users[]`

<!-- BEGIN GENERATED: routes[].middleware[]<basic_auth>.params.users[] -->
<a id="cfg-routes-middleware-basic-auth-params-users"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-middleware-basic-auth-params-users)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `password_hash` | 字符串 | 必填 |  |
| `username` | 字符串 | 必填 |  |
<!-- END GENERATED -->

### `body_limit`

路由自己的请求体上限，低于监听器的 `limits.max_body_bytes`。

```fit
listener web :8080

route {
	match { path /upload }
	middleware body_limit { max_bytes 100000000 }
	handler respond { body ok }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<body_limit>.params -->
<a id="cfg-routes-middleware-body-limit-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-middleware-body-limit-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `max_bytes` | 整数，≥ 0 | 必填 |  |
<!-- END GENERATED -->

### `cache`

按 RFC 9111 的规则保存响应：在由一个 zone 的路由共享的有界内存层中，以及（设置 `disk` 时）在自己的线程池上写入磁盘；多个
请求同时要同一内容时只取一次（缓存锁），其余等待；可以在刷新时、或上游失败时以过期内容应答。经 Admin API 的
`POST /cache/purge` 按 URL、URL 前缀、标签或 zone 清除。详见[缓存指南](../guides/caching.zh-CN.md)。

```fit
listener web :8080

upstream app 127.0.0.1:9000

route {
	match { path /assets/* }
	middleware cache {
		zone assets
		max_bytes 256MiB
		default_ttl 10m
		stale_while_revalidate 1m
		disk { path cache/assets; max_bytes 10GiB }
	}
	handler proxy { upstream app }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<cache>.params -->
<a id="cfg-routes-middleware-cache-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-middleware-cache-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `default_ttl` | 时长 |  |  |
| `disable_lock` | 布尔值 |  |  |
| `disk` | [对象](#cfg-routes-middleware-cache-params-disk) |  |  |
| `lock_timeout` | 时长 | `"5s"` |  |
| `max_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_entry_bytes` | 整数，≥ 0 | `1048576` |  |
| `max_entry_size` | 整数，≥ 0 | `1048576` | 已弃用。 |
| `max_size` | 整数，≥ 0 | `134217728` | 已弃用。 |
| `stale_if_error` | 时长 |  |  |
| `stale_while_revalidate` | 时长 |  |  |
| `zone` | 字符串 | `"default"` |  |
<!-- END GENERATED -->

#### `cache` 的 `disk`

<!-- BEGIN GENERATED: routes[].middleware[]<cache>.params.disk -->
<a id="cfg-routes-middleware-cache-params-disk"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-middleware-cache-params-disk)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 |  |
| `max_bytes` | 整数，≥ 0 | `1073741824` |  |
| `max_entries` | 整数，≥ 0 | `100000` |  |
| `max_size` | 整数，≥ 0 | `1073741824` | 已弃用。 |
<!-- END GENERATED -->

### `circuit_breaker`

路由的请求失败或变慢过多时立即答 503，之后放过少量请求再试。

```fit
listener web :8080

upstream app 127.0.0.1:9000

route {
	middleware circuit_breaker {
		window 10s
		error_ratio 0.5
		slow_threshold 2s
		open_duration 30s
	}
	handler proxy { upstream app }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<circuit_breaker>.params -->
<a id="cfg-routes-middleware-circuit-breaker-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-middleware-circuit-breaker-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `error_ratio` | 数，0 到 1 | `0.5` |  |
| `half_open_requests` | 整数，≥ 1 | `5` |  |
| `min_requests` | 整数，≥ 1 | `20` |  |
| `open_duration` | 时长 | `"30s"` |  |
| `slow_ratio` | 数，0 到 1 | `0.5` |  |
| `slow_threshold` | 时长 |  |  |
| `statuses` | 整数的列表 |  |  |
| `window` | 时长 | `"10s"` |  |
<!-- END GENERATED -->

### `client_cert`

在 `tls.client_auth` 的 mode 为 `verify_if_given` 的监听器上，要求某条路由的客户端出示证书，并把证书主题传下去。

```fit
listener mtls :8443 http/1.1 h2 {
	tls {
		certificates { cert_file certs/example.com.pem; key_file certs/example.com.key }
		client_auth { ca_files certs/ca.pem; mode verify_if_given }
	}
}

upstream app 127.0.0.1:9000

route {
	match { path /internal/* }
	middleware client_cert { subject_header X-Client-Subject }
	handler proxy { upstream app }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<client_cert>.params -->
<a id="cfg-routes-middleware-client-cert-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-middleware-client-cert-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `optional` | 布尔值 |  |  |
| `subject_header` | 字符串 |  |  |
<!-- END GENERATED -->

### `compress`

按客户端的 `Accept-Encoding` 及其 q 值，以 zstd、brotli 或 gzip 压缩响应，流式响应体逐次写入逐次编码。

TLS 上的压缩可能泄露秘密（BREACH）：响应既带有秘密（CSRF 令牌、会话标识）又回显请求发送的内容（查询参数、表单字段）时，
能让受害者的浏览器发送大量请求的攻击者可以从压缩后的长度逐字节推出秘密。这样的路由不要用 `compress`，或让应用为每个响应重新
掩码秘密，与 nginx 和 Caddy 文档的建议相同（[威胁模型，L13](../security/threat-model.zh-CN.md#已知的局限)）。

```fit
listener web :8080

route {
	middleware compress { encodings zstd br gzip; min_bytes 1024 }
	handler static { root public }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<compress>.params -->
<a id="cfg-routes-middleware-compress-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-middleware-compress-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `brotli_level` | 整数，1 到 11 |  |  |
| `encodings` | 字符串：`zstd`、`br`、`gzip`的列表 | `["zstd", "gzip", "br"]` |  |
| `gzip_level` | 整数，1 到 9 |  |  |
| `level` | 字符串：`fastest`、`default`、`better` | `"fastest"` |  |
| `max_in_flight` | 整数，≥ 1 | `1024` |  |
| `min_bytes` | 整数，≥ 0 | `1400` |  |
| `min_length` | 整数，≥ 0 | `1400` | 已弃用。 |
| `zstd_level` | 整数，1 到 22 |  |  |
<!-- END GENERATED -->

### `concurrency_limit`

路由同时进行的请求至多 `max` 个；再多一个立即以 `status` 应答。

```fit
listener web :8080

upstream app 127.0.0.1:9000

route {
	middleware concurrency_limit { max 100 }
	handler proxy { upstream app }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<concurrency_limit>.params -->
<a id="cfg-routes-middleware-concurrency-limit-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-middleware-concurrency-limit-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `max` | 整数，≥ 1 | 必填 |  |
| `status` | 整数 | `429` |  |
<!-- END GENERATED -->

### `forward_auth`

经 akio 的客户端询问认证服务请求能否通过，期间请求挂起：2xx 放行，并把 `copy_headers` 指定的字段复制到请求上；其他应答
返回给客户端。

```fit
listener web :8080

upstream auth 127.0.0.1:9091
upstream app 127.0.0.1:9000

route {
	middleware forward_auth {
		upstream auth
		uri /verify
		copy_headers Remote-User Remote-Email
	}
	handler proxy { upstream app }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<forward_auth>.params -->
<a id="cfg-routes-middleware-forward-auth-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-middleware-forward-auth-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `upstream` | 字符串 | 必填 |  |
| `copy_headers` | 字符串的列表 |  |  |
| `request_headers` | 字符串的列表 |  |  |
| `timeout` | 时长 | `"10s"` |  |
| `uri` | 字符串 | `"/"` |  |
<!-- END GENERATED -->

### `headers`

设置、添加和删除进入的请求和发出的响应的头部字段。

```fit
listener web :8080

route {
	middleware headers {
		request { set { X-Forwarded-Proto https } }
		response {
			set { Strict-Transport-Security "max-age=31536000" }
			delete Server
		}
	}
	handler respond { body hello }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<headers>.params -->
<a id="cfg-routes-middleware-headers-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-middleware-headers-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `request` | [对象](#cfg-routes-middleware-headers-params-request) |  |  |
| `response` | [对象](#cfg-routes-middleware-headers-params-response) |  |  |
<!-- END GENERATED -->

#### `headers` 的 `request` 和 `response`

<!-- BEGIN GENERATED: routes[].middleware[]<headers>.params.request -->
<a id="cfg-routes-middleware-headers-params-request"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-middleware-headers-params-request)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `add` | 值为字符串的列表的映射 |  |  |
| `delete` | 字符串的列表 |  |  |
| `set` | 值为字符串的映射 |  |  |
<!-- END GENERATED -->

`response` 的字段相同：

<!-- BEGIN GENERATED: routes[].middleware[]<headers>.params.response -->
<a id="cfg-routes-middleware-headers-params-response"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-middleware-headers-params-response)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `add` | 值为字符串的列表的映射 |  |  |
| `delete` | 字符串的列表 |  |  |
| `set` | 值为字符串的映射 |  |  |
<!-- END GENERATED -->

### `jwt`

用 akio-crypto 验证 JSON Web Token，密钥来自 PEM 文件、一个 secret，或由 akio 的客户端获取并定期刷新的 JWK 集合，并把声明作为
头部字段传下去。

```fit
listener web :8080

route {
	middleware jwt {
		jwks_url https://auth.example.com/.well-known/jwks.json
		issuer https://auth.example.com/
		audience api
		claims_headers { sub X-User }
	}
	handler respond { body hello }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<jwt>.params -->
<a id="cfg-routes-middleware-jwt-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-middleware-jwt-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `algorithms` | 字符串：`RS256`、`RS384`、`RS512`、`PS256`、`PS384`、`PS512`、`ES256`、`ES384`、`ES512`、`EdDSA`、`HS256`、`HS384`、`HS512`的列表 |  |  |
| `audience` | 字符串的列表 |  |  |
| `claims_headers` | 值为字符串的映射 |  |  |
| `hmac_secret_file` | 字符串 |  |  |
| `issuer` | 字符串 |  |  |
| `jwks_refresh` | 时长 | `"1h"` | 已弃用。 |
| `jwks_refresh_interval` | 时长 | `"1h"` |  |
| `jwks_url` | 字符串 |  |  |
| `leeway` | 时长 |  |  |
| `public_key_files` | 字符串的列表 |  |  |
| `token_from` | 字符串 | `"header"` |  |
<!-- END GENERATED -->

### `rate_limit`

把每个客户端（或某个键的每个值）限制为每秒 `rate` 个请求，突发至多 `burst` 个；保存的键的数量受 `max_keys` 限制。

```fit
listener web :8080

route {
	middleware rate_limit { rate 10; burst 20 }
	handler respond { body hello }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<rate_limit>.params -->
<a id="cfg-routes-middleware-rate-limit-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-middleware-rate-limit-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `rate` | 数 | 必填 |  |
| `burst` | 整数，≥ 0 |  |  |
| `ipv6_prefix` | 整数，0 到 128 | `64` |  |
| `key` | 字符串 | `"ip"` |  |
| `max_keys` | 整数，≥ 0 | `100000` |  |
| `status` | 整数 | `429` |  |
| `trusted_proxies` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `redirect`

以跳转应答，跳转到固定的 URL，或由正则表达式的分组构成的 URL。

```fit
route {
	match { host www.example.com }
	middleware redirect { to https://example.com{uri}; status 301 }
	handler respond
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<redirect>.params -->
<a id="cfg-routes-middleware-redirect-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-middleware-redirect-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `to` | 字符串 | 必填 |  |
| `regexp` | 字符串 |  |  |
| `status` | 整数 | `302` |  |
<!-- END GENERATED -->

### `rewrite`

在处理器之前改写路径：去掉或加上前缀，或替换正则表达式匹配的部分。

```fit
listener web :8080

upstream app 127.0.0.1:9000

route {
	match { path /api/* }
	middleware rewrite { strip_prefix /api }
	handler proxy { upstream app }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<rewrite>.params -->
<a id="cfg-routes-middleware-rewrite-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-middleware-rewrite-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `add_prefix` | 字符串 |  |  |
| `regexp` | 字符串 |  |  |
| `replacement` | 字符串 |  |  |
| `strip_prefix` | 字符串的列表 |  |  |
<!-- END GENERATED -->

### `wasm`

在 akio-wasm 的实例池上不加修改地运行 fit ABI 或 proxy-wasm 的 WebAssembly 插件，时间和内存都有上限，从不在 I/O 线程上。详见
[WebAssembly 指南](../guides/wasm.zh-CN.md)。

```fit
listener web :8080

route {
	middleware wasm {
		path plugins/headers.wasm
		instances 4
		timeout 50ms
	}
	handler respond { body hello }
}
```

<!-- BEGIN GENERATED: routes[].middleware[]<wasm>.params -->
<a id="cfg-routes-middleware-wasm-params"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-middleware-wasm-params)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串 | 必填 | **akit：**插件在 akio-wasm 的实例池上运行，从不在 I/O 线程上。akit 的 ABI 即 fit 的 ABI 改名之后的版本（决定 037）：fit 的插件需用改名后的 fit guest 包重新构建（如 tools/plugin-guest.sh 所做）；Proxy-Wasm 过滤器无需修改即可运行。 |
| `config` | 字符串 |  |  |
| `instances` | 整数，≥ 0 |  |  |
| `max_body_bytes` | 整数，≥ 0 | `1048576` |  |
| `max_memory` | 整数，≥ 0 | `134217728` | 已弃用。 |
| `max_memory_bytes` | 整数，≥ 0 | `134217728` |  |
| `max_streams` | 整数，≥ 0 | `1024` |  |
| `on_error` | 字符串：`fail`、`skip` | `"fail"` |  |
| `properties` | [对象](#cfg-routes-middleware-wasm-params-properties)的列表 |  |  |
| `queue` | 整数，≥ 0 | `1024` |  |
| `response` | 字符串：`all`、`headers`、`none` | `"all"` |  |
| `timeout` | 时长 | `"100ms"` |  |
| `vm_config` | 字符串 |  |  |
| `wait_timeout` | 时长 | `"1s"` |  |
<!-- END GENERATED -->

#### `wasm` 的 `properties[]`

<!-- BEGIN GENERATED: routes[].middleware[]<wasm>.params.properties[] -->
<a id="cfg-routes-middleware-wasm-params-properties"></a>

各字段的说明见英文版的[同一张表](config.md#cfg-routes-middleware-wasm-params-properties)。

| 字段 | 类型 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `path` | 字符串的列表 | 必填 |  |
| `value` | 字符串 |  |  |
<!-- END GENERATED -->

## akit 的扩展

少数字段是 akit 自己的，用于 akio 能做而 fit 的引擎做不到的事。每个都有一份决定说明其原因，并将提交给 fit；在 fit 接受之前，
设置了它的配置只有 akit 能用，因为 fit 把它当作未知字段拒绝。

<!-- BEGIN GENERATED: extensions -->
| 字段 | 类型 | 引入于 | 决定 |
| --- | --- | --- | --- |
| `engine.scheduling` | 字符串：`work_stealing`、`event_loops` | decision 092 | [092](../decisions/../decisions-pending.zh-CN.md): 监听器的连接在 epoll/kqueue 上的调度方式：akio 的 work stealing 或 event loops |
| `listeners[].sockmap` | 布尔值 | I51b | [010](../decisions/010-sockmap-relay.zh-CN.md): `tcp` 监听器的连接在能加载 akio 的 eBPF sockmap 中继时于内核中拼接 |
<!-- END GENERATED -->

## akit 尚不读取的部分

fit 配置的以下部分被整体按名称拒绝为“尚不支持”：`pprof`，以及 fit 的处理器 `websockify`。在 akit 读取的部分中，fit 的同步连接器和转换（`generate`、`memory` 和 `stdout` 之外）
按名称拒绝，上面表格里标为 **尚不支持** 的字段也同样被拒绝。[路线图](../roadmap.zh-CN.md)说明各部分何时到来，[兼容性页面](../compatibility.zh-CN.md)
列出每个字段。
