# 控制台

[English](console.md) | [简体中文](console.zh-CN.md)

控制台是一组需要用户名和密码登录的网页，从中读取和修改运行中的配置：即 fit 的控制台，akit 用 fit 自己的页面以 akit 的名字提供它。它是
`admin.console`，与 [Admin API](admin-api.zh-CN.md) 并列，在自己的登录之后于进程内调用 Admin API 的端点，因此在控制台中做的
修改与其他配置走同一条应用路径、经过同样的检查，并以控制台为来源记入 `/versions`。[配置参考](../reference/config.zh-CN.md#控制台)
列出所有字段；[决定 036](../decisions/036-console.zh-CN.md) 说明 akit 与 fit 的不同之处。

## 配置

用户是一个名字和一个 bcrypt 哈希；密码从不以明文写出。`akit hash-password` 打印从标准输入读取的密码的哈希（`-cost` 设置
bcrypt 的代价，默认 10；密码最多 72 字节）。它从不从参数中读取密码，因为本机的其他用户能看到参数。从终端输入时它询问两次，
但还不能隐藏输入的内容（akio 的 A233）；要隐藏：

```bash
read -rs p; printf '%s\n' "$p" | akit hash-password
```

fit 的哈希原样可用。然后：

```fit
admin {
	address 127.0.0.1:2019
	console {
		address 127.0.0.1:2020
		users { username admin; password_hash "$2b$10$r4CnBqUvPHMEJ2c8gc9SsOZeUyDeOB3PHsKffYxFv2ckCM4qrof.C" }
	}
}

listener web :8080 http/1.1 h2c
route { handler respond { body "hello\n" } }
```

再打开 <http://127.0.0.1:2020/>。只有 `admin`、没有监听器的配置是有效的：其余部分可以在控制台中添加。

**最快的方式：`akit run -admin`。** 它在配置省略时以默认值提供 Admin API 和控制台，并把配置保存在配置文件旁边的 store 中
（`site.json` 对应 `site.store` 及其密钥文件 `site.store.key`，0600；没有配置文件时为 `akit.store`）。配置中没有控制台用户时，
用户 `admin` 以密码 `admin` 登录，该密码须在 `-timeout`（30m）内修改：在此之前控制台只要求这一修改，Admin API 拒绝所有请求；
超时之后该密码失效，须用 `-admin` 重启 akit。修改后的密码保存在 store 中。

**非回环地址上的控制台需要 TLS**：非回环地址必须有 `cert_file` 和 `key_file`，使密码从不以明文经过网络；没有时
`akit validate` 拒绝。在回环地址上 TLS 可选，比如通过 SSH 隧道访问的控制台。`access` 指定它为哪些客户端地址提供服务
（[访问控制列表](../reference/config.zh-CN.md#访问控制列表)），在全局 `access` 之前决定，全局 `access` 也适用于控制台：
`allow 127.0.0.1 ::1` 不论全局访问控制如何都保留本机访问。与 `admin.console` 的其余部分（在 akit 启动时读取）不同，`access`
随每次应用的配置变化，证书文件也会在变化时重新读取，与 Admin API 的相同：带 `-watch-certs`（默认开启）时每个
`-watch-interval` 查看一次，SIGHUP 时也读取。续期的证书无需重启即提供给新连接，登录会话保留；加载失败的文件记录到
`admin` 日志器，正在使用的证书保留。fit 只在启动时读取控制台的证书。

## 登录与会话

- **检查密码。** 不是用户的名字用一个假哈希检查，使耗时不能区分名字；同时最多检查两个，在单独的池上进行（一个运行、16 个等待，
  再多则 `503`），从不在控制台的 I/O 线程上。
- **锁定。** 一个客户端地址 15 分钟内失败 5 次即被拒绝 15 分钟，回答 `429` 和 `Retry-After`；在安静 15 分钟之前再次被锁定时，
  时长加倍，最长一小时。IPv6 地址按 /64 计算。一个地址同一时间只检查一个；最多记录 4,096 个地址。
- **延缓的用户。** 一个用户的密码（来自任何地址）连续失败 10 次后，其检查被拒绝 2 秒，此后每再失败一次时长加倍，最长 5 分钟。
- **会话。** 登录得到一个会话：cookie `akit_console_<端口>` 中的 32 个随机字节，`HttpOnly`、`SameSite=Strict`，TLS 上还有
  `Secure`。控制台只保存其 SHA-256，在 `session_timeout`（30m）内没有请求、总计超过 `session_lifetime`（12h）、登出，或保存了
  `max_sessions`（64）个会话时作为最旧的一个结束它。会话保存在内存中：重启会让所有人登出。
- **其他网页。** 除读取外的每个请求都在 `X-Akit-Csrf` 中携带会话的 CSRF 令牌，否则得到 `403`；`Origin` 不是控制台自己的请求
  得到 `403`。回答带有只允许页面自身文件和 `frame-ancestors 'none'` 的 Content-Security-Policy、`X-Frame-Options: DENY`、
  `Referrer-Policy: no-referrer`，TLS 上还有 `Strict-Transport-Security`；API 的回答带 `Cache-Control: no-store`。

`admin` 日志记录器记录谁从哪里登录、每次失败的登录、每次登出，以及每个用户的每次修改及其应用的配置版本。

**修改密码需要 store。** 用户可以修改自己的密码（当前密码按登录的方式检查：错误的算一次失败的登录，计入锁定），或设置别人的；
新的哈希保存在 store 中（[`admin.store`](../reference/config.zh-CN.md#adminstore)，或 `akit run -admin` 保存的那个），在配置旁边，
每次启动时替换配置中该用户的哈希，因此不必修改配置文件。该用户的其他会话随之结束。没有 store 时这些端点回答 `409`，以免下次重启时
丢失修改。fit 的 store 和 akit 的可以互相打开。

## 页面

登录后即工作台：fit 自己的页面（兼容性门禁固定的 fit 提交上的 `app/workbench/web`），其中 fit 的名字改成了 akit 的
（[决定 037](../decisions/037-akit-names.zh-CN.md)）：页面上显示“akit”，发送 `X-Akit-Csrf`，读取 `Akit-Config-Version`。
`tools/console-pages.py` 复制这些页面并应用一组固定的改名规则，`crates/akit-admin/console/CHANGES` 列出了这些规则；fit 页面的其他内容
不变。其菜单是一个扁平列表：先是配置的全局页面（概览、监听器、引擎的端口、全局设置、JSON 形式的整个配置、可回滚的版本、
一致性检查、日志和账户页面），再是各协议和功能的页面。每个配置页面都是由 fit 的配置 schema 生成的表单，带每个字段的说明，以及
以文本形式编辑该页面所管配置部分的 `.conf`、`.yaml` 和 `.json` 标签页；**保存并应用**带 `If-Match` 发送草稿（或该标签页的文本），
**检查**以 `?dry_run=1` 发送。有错误的配置被拒绝，其错误显示在各自的路径处（从文本标签页发送时还显示在各自的行处）。

**日志**页面（fit 的 I157）列出 `log` 和访问日志的每个文件输出：写入那里的日志记录器、格式和时区、切割和保留设置、磁盘上的文件及其
大小和时间；**立即切割**和**立即清理**（带预览），每个操作都记入 `admin` 日志记录器；以及 `log` 和 `access_log` 的表单，其时区、切割和
保留设置无需重启即生效。

**同步**菜单（I197，fit 的 I190）包含 sync 角色的流水线：**流水线**列出每条的状态、由页面轮询画出的吞吐和延迟迷你图、读取和确认的
记录数、错误数和最后一个错误、队列以及保存的死信（还有草稿中尚未运行的流水线），以及**新建流水线**；一条流水线的**概览**提供暂停、
恢复、新快照、测试连接和试运行，以及其计数、目标和作业；**编辑**（由 schema 生成的表单，在共享草稿中，其测试连接和试运行在保存并应用
之前检查草稿）；**检查点**（设置或重置）和**死信**（重放或丢弃）；以及编辑整个 `sync` 成员的**同步配置**。每个会跳过、重放或丢失
记录的变更都先询问。这些页面调用 Admin API 的 `/sync/...`（[Admin API](admin-api.zh-CN.md#sync)）；其死信随 I196 到来。

助手用四个只读工具读取它们，不改变任何流水线：暂停、恢复、快照、检查点和死信仍由人在页面上操作。

| 工具 | 级别 | 作用 |
| --- | --- | --- |
| `sync_pipelines` | `read` | 每条流水线的状态、最后的错误、计数、吞吐、延迟和保存的死信；或一条流水线的完整状态及其运行中的配置，秘密已遮蔽 |
| `sync_test` | `read` | 测试运行中流水线的源和目标连接，不写入记录 |
| `sync_dry_run` | `read` | 运行中流水线最初的若干记录（5 条，最多 20 条）经过其变换，从检查点或起点读取，不写入任何东西 |
| `sync_dead_letters` | `read` | 一条流水线的死信（20 条，最多 100 条，可从某个 ID 之后）：错误、失败位置、尝试次数和记录 |

试运行和死信中的记录是用户的数据：其键和行中的每个值只以其类型（`(string)`、`(int)`、按名称列出的映射字段）发给模型，除非设置了
`admin.assistant.data.send_records`（设置页面的**原样发送同步试运行与死信中的记录**）；命名空间、操作、位置和错误总会发送。在管理端上，
`sync_pipelines` 和 `sync_dead_letters` 接受 `member`。技能 `sync-pipeline` 构建流水线，并找出流水线停滞、延迟、停止或积累死信的原因；
流水线的最后一个错误和其死信带有运行它的“问 AI”按钮。

akit 还不运行的部分按 fit 的样子显示，akit 像回答配置那样回答它们：

- akit 在配置中拒绝的 fit 功能（流媒体、媒体认证、WebRTC、隧道和 LLM 角色、媒体库、BitTorrent）的页面在菜单中；其表单编辑草稿，
  设置了其中之一的保存以“尚不支持”被拒绝。
- akit 没有的端点回答 404，调用它们的页面会说明：一致性检查（`/config/check`）、**本节点**（`/node`）、集群管理端的标记
  （`/node/managed`），以及媒体和 BitTorrent 页面自己的端点。
- 导入导出页面的 `store` 格式导出用该页给出的密码、或用正在运行的 store 的密钥密封的 `fitstore` 文件，并导入用其密码或 store 的
  密码打开的文件（fit 的和 akit 的都可以）；没有 store 时必须给出密码。一次只派生一个文件的密钥：其间的另一个回答 503。

### I214 起：重新设计的工作台、保存前审核与填写表单

I214 将页面更新到 fit 2026-12-03 的工作台（fit `352b70dc`，其 I243 至 I246）：

- **菜单**按分节标题（网关、配置、集群、功能、数据与传输、角色、管理）列出模块，可用 **Ctrl+K**、**⌘K** 或 **/** 过滤；主题为
  Light、Dark、Ocean、Sunset、Graphite 或跟随系统。每个文件选择框也是拖放区。原来的页面保留在 `/legacy/`（菜单底部的
  **Legacy UI**），已弃用：使用同样的 API，不再增加功能，将在之后的版本中移除。
- **本二进制没有的功能，其页面不显示**：`GET /api/workbench` 发送 `built`，即 akit 的角色 ID 和构建可能省去的 Admin API
  部分的能力（`cache`、`cache.prefix`、`sync`）。在 akit 提供 WebDAV 之前其中没有它，因此 WebDAV 页面隐藏；角色自己的控制台发送
  `null`，不隐藏任何页面。
- **常用设置在前**：字段多的对象的表单只显示常用字段（schema 的 `x-akit-common`，即 fit 的 `x-fit-common`）、必填字段和配置
  已设置的字段，其余折叠在 **更多设置** 之下。
- **模块的路由在模块内编辑**：流媒体路由、WebRTC 路由、令牌路由（媒体鉴权）、媒体库路由（媒体库）、接入路由（同步）和路由
  （BitTorrent），各是该模块处理器的路由表单；缓存页面编辑带缓存的路由，证书页面编辑每个监听器的 `tls`。
- **每次保存先审核**：**保存并应用**、导入、回滚、助手的设置以及各角色和功能的表单与对话框的保存，都先打开 **保存前审核变更**，
  按路径列出新增、删除或修改的每一项（密钥只显示为已修改），文本则列出改动的行；点 **确认并保存** 之前什么都不发送。**请 AI 审核**
  对这些变更点运行内置技能 `change-review`。审核属于工作台：Admin API 和 `akit` 命令照旧保存。
- **助手只填写表单，从不保存**：在有表单的页面或打开的对话框中，级别为 `edit` 及以上的用户可以让助手用页面工具 `page_fill`
  填写（`{"summary", "fields": [{"field", "value"}]}`，按 `editable.fields` 列出的 ID；值为字符串、数字或布尔值；至多 100 个
  字段，每个值至多 64 KiB）。页面收到调用之前，akit 拒绝页面未列出的字段、密钥字段（如此标记的、密码类型的，或标签写着
  password、secret、token、key 的）以及其他类型的值；页面会再检查一次。它从不提交：由用户保存，而保存要经过审核。`page_fill`
  只在页面显示表单时提供，`page_edit` 只在页面编辑配置时提供，`page_revert` 也能撤回填写。助手回答期间，状态行显示它在做什么、
  已用多久。

## 供脚本使用

控制台自己的端点，同 fit：

| 端点 | |
| --- | --- |
| `POST /api/login` | `{"username", "password"}`，回答 `{"user", "csrf"}` 和会话的 cookie |
| `POST /api/logout` | 结束会话（`204`） |
| `GET /api/session` | `{"user", "csrf"}` |
| `GET /api/workbench` | `{"user", "modules", "built"}`：用户、提供的模块（`admin` 及各角色的），以及本二进制编译进的内容（I214；角色自己的控制台为 `null`） |
| `GET /api/m/admin/users` | 已登录的用户、所有用户，以及是否有 store 保存它们 |
| `POST /api/m/admin/account/password` | `{"current_password", "password"}`：修改用户自己的密码（没有 store 时 `409`） |
| `POST /api/m/admin/users/password` | `{"username", "password"}`：设置另一个用户的密码（没有 store 时 `409`） |
| `GET /api/m/admin/schema` | fit 的配置 schema，与页面一样改了名，页面的表单由它生成 |
| `/api/m/admin/<路径>` | Admin API 的 `/<路径>`，用会话代替令牌，如 `GET /api/m/admin/config` |

程序保留 cookie，并在除 GET 和 HEAD 外的每个请求中把 `csrf` 放在 `X-Akit-Csrf` 中发送（发送 `X-Fit-Csrf` 的 fit 脚本要改用 akit 的名字）：

```bash
curl -c jar -H 'Content-Type: application/json' \
  -d '{"username": "admin", "password": "change me"}' http://127.0.0.1:2020/api/login
curl -b jar http://127.0.0.1:2020/api/m/admin/config
```

## 限制

| | |
| --- | --- |
| 连接 | `max_conns`（32）；超出时新连接在 accept 时被关闭 |
| 请求头 | 10 秒内读完 |
| 请求体 | `admin.max_config_bytes` 加 64 KiB，30 秒内读完；登录的请求体 4 KiB |
| 连接 | 两次请求之间保持 2 分钟；对没有有效会话的请求的回答会关闭连接 |
| 同时检查的密码 | 2 个，在一个单线程、16 个等待的池上 |
| 失败的登录 | 每个地址（IPv6 按 /64）15 分钟内 5 次，之后拒绝 15 分钟，一次只检查一个；最多记录 4,096 个地址 |

fit 还会在没有登录的连接打开 5 秒后关闭它，并在 `max_conns` 个连接都已打开时关闭最旧的未登录连接以腾出位置，为已登录的连接保留
四分之一；akit 等 akio 支持这一点（A232）。
