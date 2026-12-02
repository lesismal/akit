# WebDAV

[English](webdav.md) | [简体中文](webdav.zh-CN.md)

akit 的 `webdav` 处理器用 akio 的 `akio-webdav` 经 WebDAV（RFC 4918 的 1、2 类）提供一个目录，如同 fit 的 `webdav`
处理器用 fib 的实现：作为 macOS Finder、Windows 资源管理器和 Linux 文件管理器的网络驱动器，作为 rclone、Cyberduck 和
同步应用写入的目标。它在 HTTP/1.1、HTTP/2 和 HTTP/3 上应答所有 WebDAV 方法，经 akit 通过 WebDAV 一致性测试套件
litmus：104 个测试全部通过，位于 `basic_auth` 之后，在前缀之下和用户自己的目录中都是如此。它的配置与 fit 逐字段相同。

处理器自己不做认证：由路由的中间件做（`basic_auth`、`forward_auth`、`jwt` 或 `client_cert`），处理器为其放行的用户
服务。每个参数都在[配置参考](../reference/config.zh-CN.md)的 `webdav` 下。

## 一个共享

```json not-config
{
  "match": {"path": ["/dav", "/dav/*"]},
  "middleware": [{"module": "basic_auth", "params": {
    "users": [{"username": "alice", "password_hash": "$2a$14$..."},
              {"username": "guest", "password_hash": "$2a$14$..."}]
  }}],
  "handler": {"module": "webdav", "params": {"root": "/srv/dav", "read_only_users": ["guest"]}}
}
```

`akit hash-password` 生成哈希。共享所在的 URL 路径取自路由，这里是 `/dav`；路由用其他方式匹配时取 `prefix`。位于没有
中间件认证的路由上的可写共享是合法的（用于可信网络），加载时给出警告（`akit validate`、`akit run`、Admin API）。

## 谁能做什么

- **锁属于用户**：锁以中间件放行的用户的名义取得，其他用户既不能解锁，也不能凭其令牌在其下写入。
- **`read_only`** 只服务 OPTIONS、GET、HEAD 和 PROPFIND，其他方法答 405，并报告 WebDAV 1 类，Finder 和资源管理器
  据此只读挂载。**`read_only_users`** 中的用户如此被服务；设置 **`write_users`** 时只有其中的用户可写，其他人（包括
  没有中间件认证的请求）只读。
- **`user_dirs`** 让每个用户以 `root/<user>` 作为整个共享，在其第一个请求时创建：他们碰不到别人的任何东西，包括锁。
  没有用户的请求答 403；用户名不能在所有平台上作为目录名（为空、以点开头、含 `/`、`\`、控制字符或 `<>:"|?*` 之一、
  设备名），或与之前服务过的用户只差大小写，也答 403。一个配置的生命周期内最多为 10000 个用户提供目录。
- **`dotfiles`** 默认 `allow`，因为 Finder 会在复制的文件旁写入 `._` 和 `.DS_Store`；`deny` 隐藏以点开头的名字
  （404，不在列表中出现）。以 `.~akio-put-` 开头的名字是上传的临时文件，属于处理器自己，无论如何都答 403。
- **`browse: false`** 对浏览器 GET 目录答 403；WebDAV 客户端用 PROPFIND 列目录，不受影响。

## 客户端

| 客户端 | 地址 | 说明 |
| --- | --- | --- |
| macOS Finder | 前往 → 连接服务器，`https://host/dav/` | 会写入 `._` 和 `.DS_Store`：保持 `dotfiles: allow` |
| Windows 资源管理器 | 映射网络驱动器，`\\host@SSL\dav` | 只在 HTTPS 上使用 Basic 认证；超过 50 MB 的文件需调高客户端注册表的 `FileSizeLimitInBytes` |
| GNOME Files、KDE Dolphin | `davs://host/dav/` | |
| davfs2 | `mount -t davfs https://host/dav/ /mnt/dav` | 每打开一个文件取一把锁：`max_locks`（10000）要足够大 |
| rclone | `rclone config create dav webdav url=https://host/dav/ vendor=other` | 依赖 ETag 和修改时间，处理器会给出 |
| cadaver、Cyberduck、同步应用 | `https://host/dav/` | |

## 磁盘与上限

没有任何东西在 akio 的 I/O 线程上等待磁盘：请求的每次文件系统调用都在一个线程数和队列都有上限的池上进行，每个
`disk_io_timeout` 一个池。池在 `disk_io_timeout`（30s）内无法接手的请求（队列已满，或工作线程被卡住的磁盘占住）答 503
并带 `Retry-After`。上传边到达边写入目标旁的临时文件，只有请求体完整之后才替换目标，因此失败或中断的上传保留旧内容；
比磁盘快的客户端会被放慢。目录的提供方式保证任何请求都无法离开它，无论经 `..` 还是符号链接。

上传受 `limits.max_body_bytes`（默认 16 MiB）限制，它作用于所有监听器：要上传更大的文件就调高它，并用
`max_upload_bytes` 单独限制这个处理器。整棵树的 PROPFIND（Depth infinity）除非设置 `allow_propfind_infinity` 否则被拒，
且最多应答 `max_propfind_responses` 个资源；超过 `max_xml_bytes`（1 MiB）的 XML 请求体答 413。

## 锁与属性

锁和死属性保存在内存中，按所服务的目录区分：服务同一目录的路由共享它们，只要还有配置服务该目录，它们就跨过配置重载，
但不跨重启（fit 把死属性放在文件旁的 `.davprops` 文件中）。最多持有 `max_locks` 把锁，不刷新时每把最多持续
`max_lock_timeout`（1h）。

除非共享，每个实例保存自己的锁。多个实例在负载均衡之后服务同一目录（例如在 NFS 上）时，用 `shared_locks` 把锁放在
Redis 中，这样客户端经一个实例锁住的文件不能经另一个实例修改（同一名字上的 fit 实例也共享它们：脚本是 fit 的）：

```json not-config
{"module": "webdav", "params": {"root": "/mnt/nfs/dav", "shared_locks": {
  "name": "team-dav", "redis": {"address": "10.0.0.5:6379", "password_file": "/etc/akit/redis.pw"}
}}}
```

- **Redis 6.2 或更新版本，或 Valkey**，单机或主节点，不支持 Redis Cluster。每个锁操作是一次 Lua 脚本运行，跨实例原子，
  锁按 Redis 的时钟到期。其 `maxmemory-policy` 必须是 `noeviction`；`max_locks` 限制所有实例的锁总数。
- **`name`** 说明是哪个目录的锁：服务该目录的每个实例设置同一个名字。省略时为根目录的绝对路径。键以 `prefix`
  （`fit/webdav/`）开头，然后是名字。
- **Redis 在 `request_timeout`（2s）内不可达时**，修改、LOCK、UNLOCK 和刷新答 503 并带 `Retry-After`，绝不当作没有锁来
  服务；GET 和 PROPFIND 照常。失败后实例等一秒再访问 Redis。

不使用 `shared_locks` 时，用会话粘滞把一个客户端的写请求发往同一实例。

## 媒体库

`library` 以只读方式提供一个 `media_library`，代替 `root`，供 Infuse、Kodi、VLC 等浏览和播放：可提供的条目文件（各版本、
音轨、字幕、海报）位于其根下的路径，多个根合并为一棵树；附属文件、媒体库不列出的文件和探测失败的条目不在其中。列表来自
目录而非磁盘，随每次扫描结束而变化；扫描后改动过的文件在下次扫描前答 404。媒体库第一次扫描结束之前，请求答 503 并带
`Retry-After`。只有 `prefix`、`read_only`、`dotfiles`、`browse` 以及 PROPFIND 和 XML 的上限适用；`root`、`user_dirs`、
用户列表、`shared_locks`、锁和上传的上限以及 `disk_io_timeout` 与它一起出现时被拒。

## 运维

Admin API，需要其令牌：

| 方法与路径 | 作用 |
| --- | --- |
| `GET /webdav` | 所服务的目录：其处理器、锁及上限（`locks_in`：`memory` 或 `redis`，后者的计数为所有实例的）、按方法的请求数、上传和下载的字节数、替换了目标的上传与失败的上传、因磁盘被拒的请求，以及池的队列 |
| `GET /webdav/locks[?root=]` | 持有的锁：路径、令牌、深度、范围、用户、所有者和到期时间 |
| `DELETE /webdav/locks/{token}` | 删除一把锁，无论谁持有 |
| `POST /hash-password` | 密码的 bcrypt 哈希，供控制台的共享向导使用 |

`GET /node` 列出能力 `webdav` 和 `hash_password`。指标按 `root`：`fit_webdav_requests_total`（按 `method`）、
`fit_webdav_bytes_total`（按 `direction`，`upload` 与 `download`）、`fit_webdav_puts_total`（按 `result`，`ok` 与
`failed`）、`fit_webdav_locks`、`fit_webdav_overloaded_total`；以及按池的 `disk_io_timeout` 的 `fit_webdav_pool_queued`。

## 测试

akio-webdav 的测试覆盖 akit 使用的选项（被占住的池在等待期满后答 503、只读、隐藏名字、各种上限、锁属于其用户、锁存储
不可达）。akit-webdav 的测试覆盖前缀下的每个方法、用户、用户目录、只读用户、上限、跨重载保留的共享以及 Admin API。经
akit 二进制（`crates/akit/tests/webdav.rs`）：经 HTTP/1.1 按长度和 chunked 上传 12 MiB，经 h2c 整体上传；超过上限的
上传答 413，目标保持不变；慢上传者和慢下载者存在时其他请求照常；上传、下载和 3000 个条目的 PROPFIND 中途断开，不留下
临时文件；`basic_auth` 之后的 `user_dirs`。CI 的 `webdav-clients` 任务对二进制运行 litmus（所有套件）、rclone 和
cadaver（`AKIT_WEBDAV_CLIENTS=1 cargo test -p akit --test webdav real_clients`，三者需在 `PATH` 上）。
