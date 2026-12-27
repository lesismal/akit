# HttpArena：akit（akio 三种模式）vs nginx、okena、naati、fit（2026-12-06，gpu51）

[English](report.md) | 简体中文

## 0. 版本与方法

- **HttpArena**：上游 `MDA2AV/HttpArena` main `6c452a315`，只保留一处本地改动：`scripts/lib/profiles.sh`
  的服务端 cpuset 改为本机的 `0-3,8-11`。全部条目属于 **infrastructure（反向代理/静态文件服务器）组**，
  用 HttpArena 自己的打分器（`gen_leaderboard_data.py`）在这一组内单独计分。
- **akit**：main `b5b17819`（钉住 akio `bcc7879e`），条目程序与 11 月的 akit 条目相同（`tools/Cargo.toml.akit-entry`，
  和 fit 条目同一份 `.conf`），三个镜像：

  | 条目 | akio 调度（`engine.scheduling`） | 后端 |
  |---|---|---|
  | akit | `work_stealing` | epoll（`AKIO_DEFAULT_BACKEND=epoll`） |
  | akit-tuned | `event_loops` | io_uring（`AKIO_DEFAULT_BACKEND=uring`；已在容器里确认 16 个 io_uring 实例） |
  | akit-evloop | `event_loops` | epoll |

- **fit-main**：HttpArena 的 fit 条目程序，fit 升到 main `2d623d65`（随之 fib v1.12.0）。
- **对照（HttpArena 自己的条目，原样构建）**：nginx 1.31.4、okena `6855d0b`、naati v0.1.4、
  fit（条目钉住的 fit v1.0.0 / fib v1.8.0，作为参照）。
- **测法**：服务端 cpuset `0-3,8-11`（8 个 CPU），压测器 `4-7,12-15`；`benchmark.sh` 每项跑 3 次取最好；
  共 3 轮，每轮框架顺序轮转，每轮一个独占的 `quiet.sh run` 窗口。下面的数字都是 3 轮的中位数。
  - 前 7 个条目：12-06 12:54–13:56、14:06–15:02、16:08–17:05（第 3 轮前另一个会话的 WS A/B 和 profile 占用了主机约 1 小时）。
  - **naati 是后来加的**，在同一主机、同样设置下单独跑了 3 轮：17:16–17:36、17:41–18:02、18:07–18:27。
    和其他条目相隔 1–5 小时；3 轮内各条目的极差绝大多数在 ±1% 以内，没有看到主机漂移。
- **订阅的测试不同**：akit、fit、nginx 订阅 11 项；okena 另有 async、latency-10k/1m、json-comp、8gbit、gRPC（共 18 项）；
  naati 再加 WebSocket（21 项）。**infrastructure 组只给 9 项计分**：h1 = baseline、pipelined、limited-conn、json-tls、
  static-tls；h2 = baseline-h2、static-h2；h3 = baseline-h3、static-h3。h2c、json-h2c 和其余各项只作参考。
- **打分**：分数和名次都来自同一个计算：先取每项 3 轮的中位数，再用 HttpArena 打分器算一次（12-05 的 akio 报告里
  分数和名次分别来自两种算法，这次统一了）。另外修正了打分脚本按显示名查 meta 的问题：改名的条目（h6-akit 等）
  以前查不到 meta，会被当成别的组。
- **异常**：stock fit 的 static-h2 每轮都有 1–3 次运行因 h2load 收到失败请求被判无效（每轮 4–5 次），取的是剩下有效的那次；
  akit（第 2 轮）和 akit-tuned（第 3 轮）各有 1 次运行被判无效，同样有有效结果。
- 跑完已清理：h6-* 条目目录和镜像、naati 镜像、临时目录；sysctl 按 `/etc/sysctl.d` 改回。

## 1. 综合分（infrastructure 组，3 轮中位数结果）

| 条目 | h1 | h2 | h3 | **总分** |
|---|---:|---:|---:|---:|
| **okena** | 4492 #2 | **1856 #1** | 1928 #4 | **8276** |
| **akit-tuned** | 4472 #3 | 1692 #3 | **1949 #1** | **8113** |
| naati | **4913 #1** | 1346 #5 | 1770 #7 | 8028 |
| akit-evloop | 4336 #4 | 1720 #2 | 1948 #2 | 8004 |
| akit | 4225 #5 | 1690 #4 | 1944 #3 | 7860 |
| fit（v1.0.0） | 3752 #6 | 989 #6 | 1922 #5 | 6663 |
| fit-main | 3750 #7 | 971 #7 | 1864 #6 | 6584 |
| nginx | 3419 #8 | 454 #8 | 977 #8 | 4851 |

三轮的分数都很稳（每族极差多在 ±1% 以内；naati h2 一轮偏低 1248/1351/1352）。

**结论**：
- **akit-tuned 第二**，比 okena 低 2.0%，比 naati 高 1.1%；akit-evloop、akit 分列第四、第五。
  akit 三种模式都明显领先 fit（+18–23%）和 nginx（+62–67%）。
- **okena 第一靠 h2**：baseline-h2 7.07–7.39M req/s，只用约 4 个 CPU（~405%）；akit 5.1–5.3M，用满 8 个 CPU。
  按每 CPU 吞吐算，okena 约是 akit 的 2.7 倍。okena 的 h1 分低于 naati 主要是 pipelined。
- **naati 的 h1 第一靠 pipelined**：13.93M req/s，是 akit-tuned（7.46M）的 1.87 倍、okena 的 1.73 倍；
  pipelined 在 infrastructure 组计分（框架组不计），场内最好由 naati 设定，所以其他所有条目的 pipelined 分都只有 0.09–0.58。
  naati 的 h2（4.2–4.4M）、h3 不如 akit。
- **akit 领先的项**：static-h2（akit-evloop 827k/807k，okena 732k/668k，naati 715k/512k）、static-h3（403k）、
  json-tls / static-tls（与 okena 持平）、baseline-h3（akit 2.06M，okena 2.17M 但只用 1.3 个 CPU）。
- **fit-main 比 fit v1.0.0 略低**：baseline-h2/h2c 低 1–7%，baseline-h3 低 4%，h1 和 static 各项持平。值得在 fit 那边查一下 fib v1.8.0 → v1.12.0 的 H/2、H/3 路径。

### 各计分项得分（0–1000，相对场内最好）

| 项目 | akit | akit-tuned | akit-evloop | fit-main | fit | nginx | okena | naati |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| baseline | 809 | 961 | 846 | 738 | 730 | 784 | 920 | **1000** |
| pipelined | 493 | 536 | 504 | 321 | 328 | 88 | 577 | **1000** |
| limited-conn | 942 | 983 | 985 | 884 | 886 | 956 | **1000** | 987 |
| json-tls | 989 | 995 | **1000** | 832 | 834 | 856 | 994 | 954 |
| static-tls | 991 | 997 | **1000** | 974 | 975 | 735 | **1000** | 972 |
| baseline-h2 | 716 | 714 | 720 | 354 | 370 | 132 | **1000** | 595 |
| static-h2 | 974 | 978 | **1000** | 617 | 619 | 322 | 856 | 751 |
| baseline-h3 | 950 | 949 | 951 | 898 | 943 | 714 | **1000** | 837 |
| static-h3 | 994 | **1000** | 997 | 966 | 979 | 263 | 928 | 933 |

## 2. 各测试项：吞吐 / CPU% / 内存峰值（MiB）

CPU% 是 HttpArena 在最好那次运行里用 `docker stats` 取的平均值，800% = 服务端全部 8 个 CPU；内存是同一次运行的峰值。
粗体为该项最好吞吐。p50/p99 和每轮数字见 `raw/tables.md`。

### H/1.1（计分：baseline、pipelined、limited-conn、json-tls、static-tls）

| 测试 | akit | akit-tuned | akit-evloop | fit-main | fit | nginx | okena | naati |
|---|---|---|---|---|---|---|---|---|
| baseline 4096c | 1.04M / 836 / 61 | 1.23M / 772 / 81 | 1.08M / 816 / 59 | 945k / 813 / 68 | 934k / 811 / 66 | 1.00M / 854 / 476 | 1.18M / 820 / 100 | **1.28M** / 769 / 242 |
| pipelined 4096c | 6.87M / 835 / 62 | 7.46M / 811 / 83 | 7.02M / 881 / 60 | 4.47M / 822 / 74 | 4.57M / 868 / 75 | 1.22M / 816 / 496 | 8.04M / 817 / 117 | **13.93M** / 776 / 237 |
| limited-conn 4096c | 832k / 794 / 70 | 869k / 731 / 85 | 870k / 798 / 69 | 781k / 792 / 74 | 783k / 790 / 73 | 845k / 759 / 479 | **884k** / 764 / 111 | 872k / 719 / 287 |
| json-tls 4096c | 439k / 710 / 109 | 441k / 618 / 120 | **444k** / 676 / 105 | 369k / 746 / 139 | 370k / 796 / 110 | 380k / 811 / 682 | 441k / 476 / 146 | 423k / 534 / 649 |
| static-tls 1024c | 329k / 621 / 55 | 331k / 480 / 81 | **332k** / 481 / 61 | 324k / 605 / 50 | 324k / 592 / 48 | 244k / 782 / 505 | 332k / 505 / 50 | 323k / 530 / 457 |

### H/2（计分：baseline-h2、static-h2；h2c 和 json-h2c 只作参考）

| 测试 | akit | akit-tuned | akit-evloop | fit-main | fit | nginx | okena | naati |
|---|---|---|---|---|---|---|---|---|
| baseline-h2 256c | 5.22M / 778 / 31 | 5.22M / 798 / 42 | 5.29M / 805 / 31 | 2.95M / 802 / 143 | 3.08M / 803 / 140 | 966k / 803 / 461 | **7.39M** / 405 / 88 | 4.36M / 773 / 193 |
| baseline-h2 1024c | 5.13M / 765 / 57 | 5.11M / 764 / 68 | 5.13M / 765 / 54 | 2.17M / 763 / 453 | 2.26M / 766 / 469 | 944k / 804 / 508 | **7.07M** / 404 / 151 | 4.24M / 767 / 399 |
| static-h2 256c | 793k / 804 / 76 | 792k / 802 / 103 | **827k** / 803 / 78 | 541k / 774 / 401 | 545k / 801 / 346 | 265k / 820 / 504 | 732k / 775 / 248 | 715k / 748 / 501 |
| static-h2 1024c | 799k / 765 / 381 | 806k / 767 / 242 | **807k** / 769 / 387 | 467k / 801 / 1229 | 467k / 803 / 1126 | 261k / 785 / 626 | 668k / 805 / 770 | 512k / 795 / 1229 |
| baseline-h2c 256c | 6.52M / 805 / 27 | 6.57M / 800 / 39 | 6.60M / 803 / 26 | 3.83M / 803 / 120 | 4.12M / 806 / 164 | 664k / 803 / 450 | **7.83M** / 409 / 105 | 4.43M / 769 / 191 |
| baseline-h2c 1024c | 6.44M / 803 / 40 | 6.49M / 763 / 56 | 6.52M / 802 / 39 | 3.07M / 763 / 316 | 3.24M / 801 / 313 | 657k / 767 / 468 | **7.58M** / 407 / 196 | 4.40M / 767 / 227 |
| baseline-h2c 4096c | 6.17M / 788 / 76 | 6.24M / 776 / 106 | 6.24M / 784 / 77 | 2.87M / 804 / 905 | 2.89M / 754 / 955 | 658k / 803 / 542 | **6.69M** / 381 / 391 | 4.31M / 750 / 290 |
| json-h2c 1024c | 1.12M / 773 / 45 | 1.11M / 809 / 64 | 1.12M / 807 / 44 | 828k / 766 / 1843 | 841k / 765 / 2560 | 455k / 783 / 464 | **2.53M** / 806 / 143 | 1.34M / 803 / 230 |
| json-h2c 4096c | 1.10M / 809 / 96 | 1.10M / 812 / 119 | 1.10M / 812 / 96 | 748k / 803 / 3277 | 778k / 802 / 5837 | 423k / 827 / 525 | **2.39M** / 804 / 452 | 1.31M / 762 / 294 |

### H/3（计分：baseline-h3、static-h3）

| 测试 | akit | akit-tuned | akit-evloop | fit-main | fit | nginx | okena | naati |
|---|---|---|---|---|---|---|---|---|
| baseline-h3 64c | 2.06M / 324 / 40 | 2.06M / 323 / 43 | 2.06M / 322 / 40 | 1.95M / 511 / 67 | 2.04M / 540 / 70 | 1.55M / 395 / 522 | **2.17M** / 134 / 246 | 1.81M / 320 / 516 |
| static-h3 64c | 401k / 583 / 230 | **403k** / 584 / 242 | 402k / 588 / 222 | 389k / 745 / 139 | 395k / 738 / 137 | 106k / 781 / 642 | 374k / 404 / 244 | 376k / 773 / 574 |

### 只有 okena / naati 订阅的项（不计分）

| 测试 | okena | naati |
|---|---|---|
| async 32000c | 502k / 761 / 749 | **654k** / 814 / 2150 |
| json-comp 4096c | **272k** / 822 / 61 | 169k / 789 / 258 |
| json-comp 16384c | **270k** / 850 / 140 | 166k / 790 / 483 |
| unary-grpc 256c / 1024c | **3.05M** / 267 / 114；**2.98M** / 275 / 134 | 2.60M / 485 / 195；2.52M / 490 / 233 |
| unary-grpc-tls 256c / 1024c | **2.96M** / 272 / 87；**2.85M** / 288 / 169 | 2.52M / 494 / 229；2.41M / 486 / 429 |

固定速率（每请求 CPU µs / 内存 MiB）：latency-10k okena 9.32 / 34、naati 9.93 / 162；latency-1m okena 7.26 / 37、
naati 7.24 / 213；8gbit okena 18.75 / 43、naati 19.50 / 243。

naati 的 WebSocket（只有它订阅）：echo-ws 512/4096/16384c 1.51M / 1.48M / 1.16M（CPU 730–768%，内存 206–354 MiB）；
echo-ws-pipeline 23.25M / 22.24M / 17.73M（764–799%，206–354 MiB）；echo-ws-limited 860k / 839k。
作为参考，12-05 akio-tuned 的 echo-ws-pipeline 512c 是 20.94M，aegon 21.65M（不同的一天，不同的场地）。

### 内存小结

- **akit 在大多数项上内存最低**：h1、h2c、baseline-h2 都在 26–120 MiB；static-h2 1024c 和 static-h3 是例外（222–387 MiB）。
- okena 50–770 MiB（async 749 MiB）；naati 190–1229 MiB（async 2.1 GiB）；nginx 稳定在 450–680 MiB。
- **fit 在 H/2 上内存很高**：json-h2c 4096c fit-main 3.3 GiB、fit 5.8 GiB；static-h2 1024c 1.1–1.2 GiB。

## 3. akit 三种模式对比（以 akit-evloop 为 1）

| 测试 | akit（work stealing）/ evloop | akit-tuned（io_uring）/ evloop |
|---|---:|---:|
| baseline 4096c | 0.956 | **1.136** |
| pipelined 4096c | 0.978 | 1.063 |
| limited-conn 4096c | 0.957 | 0.998 |
| json-tls / static-tls | 0.989 / 0.991 | 0.995 / 0.997 |
| baseline-h2 256c / 1024c | 0.989 / 1.000 | 0.987 / 0.995 |
| static-h2 256c / 1024c | 0.959 / 0.990 | 0.957 / 0.999 |
| baseline-h2c 各连接数 | 0.988–0.989 | 0.995–0.999 |
| json-h2c、H/3 | 0.997–1.004 | 0.993–1.003 |

- io_uring 只在明文 HTTP/1.1 上有收益（baseline +13.6%、pipelined +6.3%）；TLS、H/2、H/3 吞吐持平。
  CPU 上，json-tls 的 akit-tuned 用 618%，akit-evloop 676%（−9%）；static-tls 两者都是约 480%，work stealing 用 621%。
- work stealing 比 event loops 低 1–4%，limited-conn 的 p99 明显更高（35.0 ms vs 8.4 ms）。

## 4. 和最好成绩的差距（计分项）

| 测试 | 最好 | akit 最好的模式 / 最好 | 说明 |
|---|---|---:|---|
| pipelined | naati 13.93M | 0.54 | 差距最大，也是 h1 分低于 naati 的主要原因 |
| baseline-h2 | okena 7.39M（405% CPU） | 0.72 | okena 每 CPU 吞吐约是 akit 的 2.7 倍；akit 是 h2 分低于 okena 的唯一原因 |
| baseline | naati 1.28M | 0.96 | |
| baseline-h3 | okena 2.17M（134% CPU） | 0.95 | 压测器到顶；okena 只用 1.3 个 CPU，akit 3.2 个 |
| limited-conn | okena 884k | 0.98 | |

okena 在 H/2 上省 CPU 的原因见另一份分析（okena 源码分析）：每请求零分配、每轮跨流合帧一次写出，以及按
"上一个请求的字节"逐层 memo（HPACK 块、头字段、响应头编码）——后者在 h2load 每次发同样字节的基准里命中率很高，
真实流量下收益会小很多。

## 5. 文件

- `raw/tables.md`：全部表格（含 p50/p99、各轮分数），由 `tools/gen1206.py` 生成。
- `raw/rows.json`、`raw/results-r{1,2,3,median}/`、`raw/composite-*.json`、`raw/points-median.json`。
- `raw/logs.tar.gz`：3 轮的 benchmark.sh 日志、`validate.sh` 日志和 `env.txt`。
- `tools/`：`prep.sh`（建 akit 三个条目和 fit-main）、`build.sh`、`round.sh`、`drive.sh`、`drive-r3.sh`、
  `naati-round.sh`、`drive-naati.sh`、`pack1206.sh`、`gen1206.py`、`composite_infra.py`（infrastructure 组打分，
  按条目目录查 meta），以及 akit 条目的 Dockerfile、akit.conf、Cargo.toml 和 fit-main 的 go.mod。
