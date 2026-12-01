# sync 基准中的 akit

[English](README.md) | [简体中文](README.zh-CN.md)

akit 的 sync 用 fit 的 sync 基准测量（fit 的 I193，akit 的 I200），而不是它的副本：同样的场景、服务器、对手、
负载、在 sink 处的计数、结果和评分报告（[fit 的 bench/sync/README.md](https://github.com/lesismal/fit/blob/main/bench/sync/README.md)
说明测什么、怎么测），akit 作为一个 mover 加在 fit、Filebeat、Promtail、Alloy、Canal、Debezium、Kafka Connect、
DataX 和 Telegraf 旁边。和 HTTP 基准（[../README.zh-CN.md](../README.zh-CN.md)）一样，它只在基准机上运行
（[规则 23](../../docs/rules.zh-CN.md#10-压测)），功能任务不运行它（[规则 30](../../docs/rules.zh-CN.md#14-功能开发与压测)）：
运行属于维护者的基准任务。

## akit 如何加入 fit 的 sync 基准

| 文件 | 是什么 |
| --- | --- |
| [`overlay.sh`](overlay.sh) | 把 akit 加到 fit 的 `bench/sync` 的副本中（fit 在 [`../FIT_REV`](../FIT_REV) 处的树）：在其 `run.sh` 中加入 mover `akit` 和 `akit-base`，把 akit 加到每个场景的 mover 中、排在 fit 之后（这样 fit 的 `plan.sh` 也会测它），把 akit 的提交和镜像写入结果；遇到不认识的 `run.sh` 会拒绝，再次运行不做任何改动 |
| [`mover.sh`](mover.sh) | `run.sh` 的 `mover_up` 中这两个 mover 的分支：从镜像 `AKIT_IMAGE`（`akit-base` 用 `AKIT_BASE_IMAGE`）运行 akit，用 mover 的 CPU、该场景的配置、fit 的 mover 得到的密码，文件场景再挂上文件卷 |
| [`configs/akit`](configs/akit) | akit 在每个场景的配置：就是 fit 自己的（fit 的 `bench/sync/configs/fit`），akit 原样读取，去掉了只用于取 fit 剖析数据的 Admin API 和 `pprof`，因此不绑定任何端口；`crates/akit/tests/bench_sync.rs` 校验它们 |
| [`run.sh`](run.sh) | 在基准机上的一次运行：在那里准备 fit 的基准和 akit，启动后即返回 |

fit 自己的文件不做改动。`run.sh` 像 HTTP 基准一样在基准机上准备 fit 在 `FIT_REV` 处的树（[`../lib.sh`](../lib.sh)
的 `stage_fit`），在那里用 Go 在 fit 旁边构建 fit 的 `syncbench` 和 `benchreport`，把 akit 叠加到该副本的
`bench/sync` 上（`overlay.sh`），并用 cargo 把所要求的 ref 处的 akit 构建进镜像 `akit-bench:<id>`（`stage_akit`），
有 `-base` 时再把第二个 akit 构建进 `akit-bench:<id>-base`。运行通过基准机的 `quiet.sh` 独占地等待
`/root/bench.lock`；fit 的 `run.sh` 用前缀 `asb` 命名其容器、卷和网络，每一轮结束时删除它们，运行结束时删除
本次运行的镜像和源码（[规则 29](../../docs/rules.zh-CN.md#13-清理)）。

akit 运行的场景：`files`、`files-loki`、`mysql-es`、`mysql-kafka`、`pg-kafka`、`mysql-batch`、`rabbitmq-kafka` 和
`mssql-kafka`。MQTT 的场景（`mqtt-kafka`、`mqtt-influxdb`）等待 akit 的 `mqtt` 源（I205）：fit 和对手照常运行，
akit 的 mover 拒绝它们，`overlay.sh` 不把 akit 加入它们的 mover。akit 没有 `pprof`，所以它的各轮没有 CPU 和堆
剖析数据；需要剖析的基准任务在基准机上用 `perf` 剖析容器。

## 运行

```bash
bench/sync/run.sh main
```

以 `main` 处的 akit（一个 git ref，或 `work` 表示工作树）启动 fit 的计划（每一项 3 轮，fit、akit 和对手交替，
最后生成评分表和排名），并返回其 id。`bench/sync/run.sh -report ID` 把它取回到 `bench/results/ID`（结果在
`results/` 下，含 `tables.md` 和 `scores.md`）并打印表格；`-wait ID` 先等它结束。选项：`-scenarios`（`plan`，或
fit 的 `run.sh` 的场景，以逗号分隔）、`-n`（轮数，3）、`-movers`（用于计划以外的场景）、`-base REF`（同时运行 REF
处的 akit，作为 mover `akit-base`）、`-env`（fit 的 `run.sh` 的环境变量，如 `-env 'SIZE=smoke RECORDS=100000'`）和
`-dry`。`BENCH_DIR`（默认 `/root/akit-bench`）是脚本在基准机上准备和运行的位置。

`-dry` 准备并构建一切（fit 的基准、`syncbench`、叠加、akit 的镜像），打印运行将启动的脚本，不启动任何东西，
并删除为运行准备的内容：用来检查基准已就绪，不测量任何东西。

## 一次运行中的两个 akit 构建

`-base REF` 把 REF 处的 akit 作为 mover `akit-base` 加入，在同一次运行中、对同样的服务器与 `akit` 逐轮交替，
这样两个构建即使在有负载或在变化的机器上也能比较，就像 `bench/ab.sh` 比较 HTTP 那样。I196 的每 sink 计数器
（写出的每条记录在 I195 的 meter 旁用 relaxed 原子量计数记录数和字节数）就这样测量：`80f0225a` 是 I196 之前的
提交，`307b2d7a` 是完成它的提交。

```bash
bench/sync/run.sh -scenarios files,mysql-kafka -movers akit,akit-base -n 6 -base 80f0225a 307b2d7a
```

128 字节行的 files 场景是 akit 每秒搬运记录最多的场景，单条记录的开销在这里最明显；MySQL 到 Kafka 是流的场景。
结果中 `akit` 相对 `akit-base` 的 `records_per_sec` 和 `cpu_cores` 就是计数器的开销；开发计划的
[基准状态](../../docs/dev-plan.zh-CN.md#基准与优化状态)中有记录它的那一行。
