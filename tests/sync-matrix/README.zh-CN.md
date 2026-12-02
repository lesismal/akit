# Sync 的互操作和恢复矩阵

[English](README.md) | [简体中文](README.zh-CN.md)

I199，即 fit 的 I192 和 I222（`test/sync` 的矩阵）：akit 的每个源，对一组固定的目标，经历崩溃。对每个源，启动一条把
该源同时写入全部六个目标的流水线；向源写入混合负载（插入、更新、删除、源支持时的键变更，一个变更的事务和二到四个
变更的事务，含引号、反斜杠和非 ASCII 的文本，一个可空列），同时在 akit-sync 的崩溃点（`Point::ALL`，第一次在首个
检查点之前）一次又一次地杀掉流水线；最后每个目标都必须逐行持有源所持有的内容（fit 的 `mxModel`、`mxDiff`）。每一轮杀进程都分到一份负载，这份负载在该轮开始前
被留着不写；该轮用完这份负载后，在其崩溃点的下一次经过时杀掉流水线，所以负载很早就写完的源（SQL Server）也在每一轮
都被杀掉；一次都没杀掉的运行算失败。

## 运行

在基准机上（Linux、Docker），不在 macOS 上（规则 23 和 25）：

```sh
sh tests/sync/matrix.sh                                              # epoll
AKIO_TEST_BACKEND=uring AKIO_DEFAULT_BACKEND=uring sh tests/sync/matrix.sh   # io_uring
```

`tests/sync/matrix.sh` 通过各家族自己的脚本为每种服务器启动一个（容器 `akit-mx-*`，主机端口从 `MX_PORT` 即 29500
起），以 `AKIT_SYNC_INTEROP=required` 经 `tools/test-timeout.sh` 运行 `cargo test -p akit-sync-matrix --test matrix`，
最后删除一切（`KEEP=1` 保留服务器）。`AKIT_SYNC_MATRIX_SOURCES=postgres,kafka` 选择源的家族，`AKIT_SYNC_MATRIX=full`
运行更大的负载（1,000 行、2,500 个事务、10 次杀进程；默认 200、500 和 4）。每个源打印自己的种子，以便区分失败。

本 crate 的 `obs` 目标（I213）包含 fit 的 `TestEmbedPostgresAcrossKills`（PostgreSQL 源经 `embed` 写入 Qdrant 和
Milvus）和 `TestInfluxDBFromMQTT`（MQTT 写入 InfluxDB），都经历杀进程；`tests/sync/run.sh` 的 `obs` 家族运行它。

没有服务器时，`cargo test -p akit-sync-matrix` 对照 akit 的注册表检查每个源和目标的配置（`matrix_configs_check`）以及
负载模型，并跳过矩阵。

## 矩阵

✓：负载和杀进程之后每个目标都与源相同，epoll 和 io_uring 都是（2026-12-01，默认规模）。

| 源 | PostgreSQL 17 | MySQL 8.4 | MongoDB 8 | Elasticsearch 8.19 | ClickHouse 25.8 | Redis 7.4（键） |
| --- | --- | --- | --- | --- | --- | --- |
| PostgreSQL 17（逻辑复制） | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| MySQL 8.4（binlog） | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| MongoDB 8（change stream） | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| TiDB 经 TiCDC（Kafka 中的 canal-json） | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| Kafka（Debezium 的事件，三个 broker） | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| RabbitMQ 4.1（quorum 队列） | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| NATS 2.11（JetStream） | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| SQL Server 2022（CDC） | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| Doris 2.1（游标轮询） | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| Pulsar 4.0（一个主题，消息 ID） | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| MQTT：Mosquitto 2（QoS 1，保留的会话） | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| MQTT：EMQX 5.8（QoS 1，保留的会话） | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |

与 fit 的矩阵相同，MongoDB 的负载没有键变更（`_id` 不可变），而且与 Kafka、各队列（RabbitMQ、NATS、Pulsar、MQTT）和
Doris 一样没有多个变更的事务（每个变更是一个独立事件）；其余的两者都有。
