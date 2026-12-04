# WebDAV 对比 fit，2026-12-03

akit `0ed68f7e`（I216-I221，akio `78e11e30`）对比 fit `85a71a95`（fib v1.11.0），二者轮流加载同一份配置
（[`cfg.json`](cfg.json)）：`/dav` 上的 `webdav`，`/rdav` 上带 Redis `shared_locks` 的 `webdav`，
`/media` 上的 `library`（5 个目录，各 1,000 项），`/static` 上的 `static`（与 `/dav` 同一目录）。不做认证。
在 gpu51 上经 `quiet.sh run` 运行（独占 `/root/bench.lock`，主机服务已停）：服务器在 CPU 0-7，负载生成器
（[`bench/webdav/loadgen`](../../webdav/loadgen)，Go，HTTP/1.1 长连接）在 8-15；Redis 7.4 在 Docker 中，
走回环。每个用例预热 3 秒、测量 10 秒；两轮，先 fit 后 akit，再先 akit 后 fit；取两轮平均。此处 akit 用
epoll（akio 的默认）；io_uring 见下。原始数据：[`fit-akit-epoll.jsonl`](fit-akit-epoll.jsonl)、
[`akit-uring.jsonl`](akit-uring.jsonl)。

用例：`get-*` 为 GET 1 KiB、1 MiB、64 MiB 文件（64 个连接，64 MiB 用 8 个）；`put-len-*` 与 `put-chk-*`
为同样大小的 PUT，带长度与 chunked（64、32、8 个连接，各写自己的文件）；`propfind-1k`/`-10k` 为 1,000 和
10,000 项集合的 Depth 1（16 与 8）；`lock-mem`/`lock-redis` 把一次 LOCK 加其 UNLOCK 算作一次操作（64）；
`lib-propfind` 为 1,000 项媒体库目录的 Depth 1（16），`lib-get` 为 GET 一个 9 KB 的项（64）。

## fit 与 akit（akit 用 epoll）

| case | fit ops/s | akit ops/s | akit/fit | fit MB/s | akit MB/s | fit p99 ms | akit p99 ms | spread fit/akit % | errors fit/akit |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| get-dav-1k | 247,098 | 221,439 | 0.90 | 253 | 227 | 0.9 | 1.9 | 0/1 | 0/0 |
| get-dav-1m | 25,998 | 26,707 | 1.03 | 27,261 | 28,004 | 11.6 | 11.6 | 3/1 | 0/0 |
| get-dav-64m | 371 | 381 | 1.03 | 24,886 | 25,553 | 34.0 | 32.5 | 2/4 | 0/0 |
| get-static-1k | 386,574 | 353,362 | 0.91 | 396 | 362 | 0.6 | 0.7 | 0/0 | 0/0 |
| get-static-1m | 35,563 | 32,092 | 0.90 | 37,290 | 33,651 | 7.2 | 8.4 | 1/1 | 0/0 |
| get-static-64m | 362 | 374 | 1.03 | 24,295 | 25,130 | 34.3 | 32.7 | 1/2 | 0/0 |
| put-len-1k | 24,801 | 25,143 | 1.01 | 25 | 26 | 4.8 | 4.4 | 0/0 | 0/0 |
| put-len-1m | 913 | 1,521 | 1.67 | 958 | 1,595 | 597.4 | 108.2 | 167/11 | 0/0 |
| put-len-64m | 15 | 11 | 0.71 | 1,020 | 725 | 1194.8 | 777.7 | 51/7 | 0/0 |
| put-chk-1k | 22,372 | 22,672 | 1.01 | 23 | 23 | 5.1 | 4.6 | 0/2 | 0/0 |
| put-chk-1m | 699 | 705 | 1.01 | 733 | 739 | 109.4 | 109.3 | 1/1 | 0/0 |
| put-chk-64m | 14 | 12 | 0.85 | 953 | 805 | 1168.5 | 829.7 | 37/13 | 0/0 |
| propfind-1k | 500 | 1,531 | 3.06 | 362 | 1,047 | 66.4 | 21.1 | 1/0 | 0/0 |
| propfind-10k | 51 | 142 | 2.78 | 372 | 977 | 164.4 | 83.4 | 2/1 | 0/0 |
| lock-mem | 125,468 | 117,197 | 0.93 | 54 | 52 | 1.2 | 1.7 | 2/0 | 0/0 |
| lock-redis | 15,131 | 12,058 | 0.80 | 7 | 5 | 4.7 | 8.6 | 1/0 | 0/0 |
| lib-propfind | 465 | 4,983 | 10.71 | 312 | 3,147 | 69.1 | 9.3 | 1/1 | 0/0 |
| lib-get | 157,879 | 202,114 | 1.28 | 1,428 | 1,828 | 1.6 | 2.1 | 0/0 | 0/0 |

spread 为两轮每秒请求数的（最大 - 最小）/ 平均。

## akit，io_uring 对比 epoll

akit 设 `AKIO_DEFAULT_BACKEND=uring` 跑两轮，用例相同，对比上面的 epoll 轮。所有 PUT 留下的文件都完整
（运行后检查：64 MiB，内容即请求体的字节）。

| case | akit epoll ops/s | akit io_uring ops/s | io_uring/epoll | epoll p99 ms | io_uring p99 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| get-dav-1k | 221,439 | 210,745 | 0.95 | 1.9 | 1.7 |
| get-dav-1m | 26,707 | 26,771 | 1.00 | 11.6 | 11.6 |
| get-dav-64m | 381 | 370 | 0.97 | 32.5 | 34.2 |
| get-static-1k | 353,362 | 389,339 | 1.10 | 0.7 | 0.6 |
| get-static-1m | 32,092 | 32,998 | 1.03 | 8.4 | 7.8 |
| get-static-64m | 374 | 384 | 1.02 | 32.7 | 32.0 |
| put-len-1k | 25,143 | 25,703 | 1.02 | 4.4 | 4.3 |
| put-len-1m | 1,521 | 5,292 | 3.48 | 108.2 | 15.7 |
| put-len-64m | 11 | 66 | 6.08 | 777.7 | 178.0 |
| put-chk-1k | 22,672 | 25,563 | 1.13 | 4.6 | 4.2 |
| put-chk-1m | 705 | 5,609 | 7.96 | 109.3 | 16.1 |
| put-chk-64m | 12 | 68 | 5.63 | 829.7 | 178.0 |
| propfind-1k | 1,531 | 1,526 | 1.00 | 21.1 | 21.3 |
| propfind-10k | 142 | 142 | 0.99 | 83.4 | 83.6 |
| lock-mem | 117,197 | 116,702 | 1.00 | 1.7 | 1.6 |
| lock-redis | 12,058 | 12,044 | 1.00 | 8.6 | 8.6 |
| lib-propfind | 4,983 | 4,955 | 0.99 | 9.3 | 8.7 |
| lib-get | 202,114 | 192,146 | 0.95 | 2.1 | 1.8 |

## 结论

- **GET**：webdav 在 1 MiB 和 64 MiB 上与 fit 持平（1.03），1 KiB 为 0.90（p99 1.9 ms 对 0.9）。akit 的
  `static` 在 epoll 上 1 KiB 和 1 MiB 为 fit 的 0.91；io_uring 上 1 KiB 每秒 389k，fit 为 387k。
- **epoll 上的 PUT**：1 KiB 持平；1 MiB 带长度为 1.67，但 fit 两轮相差 167%（其 p99 597 ms；磁盘回写）；
  1 MiB chunked 持平（705 对 699）；64 MiB 为 0.71 和 0.85，约 730-800 MB/s 对 fit 的 950-1,020。
  io_uring 两轮中 PUT 快 3.5-8 倍，来自磁盘而不是后端：见下文[不经磁盘的 PUT](#不经磁盘的-put)。
  这里 1 MiB 及以上的 PUT 受这块磁盘限制，两个服务器都是。
- **PROPFIND**：1,000 和 10,000 项时 akit 为 fit 的 3.1 和 2.8 倍；`library` 为 10.7 倍（akit 的树每份
  目录清单（catalog）只建一次；p99 9 ms 对 69）。
- **LOCK/UNLOCK**：内存锁 0.93；Redis 0.80（每秒 12,058 对 15,131，p99 8.6 ms 对 4.7）。原因不在客户端：每次
  LOCK 加 UNLOCK，akit 执行 fit 的锁脚本 4 次，fit 3 次（UNLOCK 查了两次锁），而两者都受 Redis 单线程限制。自 akio 的
  `LockSystem::release`（固定于 `bcc7879e`）起 akit 执行 3 次：之后单独跑这两个用例，每秒 15,204 对 fit 的 15,192
  （此前 12,083），p99 6.5 ms 对 4.6。那次内存锁 akit 为 1.03。
- **内存**：epoll 上 akit 的峰值 RSS 595 MB，fit 269 MB（io_uring 上 730 MB）。单独运行 akit、每个用例后
  读取 VmHWM，峰值出现在 10,000 项、8 个并发的 PROPFIND Depth 1：之前 175 MB，之后 570 MB，且不归还
  （那次 fit 的峰值 335 MB 来自其 PUT）。multistatus 每个请求整体构建。akio 的 ADR-239（akit 固定于
  `5ac4ae9f`）在超过 256 项时流式输出 multistatus；同样三个 PROPFIND 用例的峰值从 55、313、495 MB 降到
  29、79、116 MB，吞吐持平（1,000 项低 3.7%）。上表是此前测得的。
- **媒体库的首次扫描**（5,000 项）：二者都在 0.52 秒内就绪。

## 不经磁盘的 PUT

同日的跟进（原始输出见 [`put-followup.txt`](put-followup.txt)）：akit 为 `c2da38cf` 的源码树（akio
`78d9e2fc`），fit `0c02dbdf`，预热 2 s，测量 6 s，一轮。

- **在磁盘上**（dav 根目录在 `/root` 下，NVMe 上的 ext4，已用 84%），只跑 akit：8 个连接按长度 PUT 64 MiB，
  epoll 每秒 12 个、io_uring 10.7 个；再开着 perf 跑一次，epoll 24.3 个、io_uring 12.0 个：同一个二进制
  前后两次差一倍。vmstat 显示写盘 600-800 MB/s、iowait 5-34%，CPU 空闲 60-90%；perf 在两个后端上剖面
  相同（memmove、内核的拷贝和页分配）。速率由磁盘决定，哪个后端碰上磁盘较好的那一分钟是偶然的。
- **在 `/dev/shm` 上**（[`put-shm.sh`](../../webdav/put-shm.sh)）：文件下面没有磁盘。

| 用例 | fit ops/s | akit epoll | akit io_uring | epoll/fit | io_uring/epoll | p99 ms fit / epoll / io_uring |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| put-len-1m（c 32） | 4,682 | 9,803 | 8,629 | 2.09 | 0.88 | 20.4 / 22.8 / 18.3 |
| put-chk-1m（c 32） | 4,326 | 7,644 | 7,610 | 1.77 | 1.00 | 23.1 / 19.6 / 18.4 |
| put-len-64m（c 8） | 95.3 | 132.3 | 129.7 | 1.39 | 0.98 | 112.7 / 82.3 / 88.7 |
| put-chk-64m（c 8） | 97.8 | 116.7 | 125.0 | 1.19 | 1.07 | 108.0 / 97.3 / 85.2 |

  去掉磁盘后 akit 的上传路径是 fit 的 1.2-2.1 倍（epoll 上 64 MiB 为 8.9 GB/s，fit 6.4），epoll 与
  io_uring 持平：akio-webdav 的上传路径在 epoll 上没有要修的。四个用例中服务器的 CPU：fit 211 s，akit
  epoll 246 s、io_uring 241 s，传的字节是 fit 的 1.2-2.1 倍。

## 未测量

慢盘下池的队列；`library` 对比 `vod` 处理器的文件路由；跨网络的 Redis（此处只有回环）；h2c 和 TLS；
fit 的其他设置。
