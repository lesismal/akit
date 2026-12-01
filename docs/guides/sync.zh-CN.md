# 同步

[English](sync.md) | [简体中文](sync.zh-CN.md)

同步把数据从生产者搬到消费者：流水线从一个**源**（文件、数据库的变更、主题、索引、存储桶、HTTP 端点）读取记录，
经过**变换**，写入一个或多个**目标**，就像 Filebeat 之于文件、Canal、Debezium 或 DataX 之于数据库。它就是 fit 的
同步角色（[fit 的决定 036](https://github.com/lesismal/fit/blob/main/docs/decisions/036-sync.md)），从同样的配置读取：
fit 有的每个连接器 akit 都有，参数与 fit 的相同；流水线的检查点文件与 fit 的逐字节相同，所以流水线可以带着它在 fit 与
akit 之间迁移。任何源都能接任何目标；流水线可以一直跟随它的源（流），也可以读完一遍就停（批处理作业）；内置连接器覆盖
不到的，用 [WebAssembly 插件](#插件)补上。各线协议（MySQL 及其复制流、PostgreSQL 及其逻辑复制、SQL Server 的 TDS、
MongoDB、Kafka、Pulsar、AMQP、NATS、MQTT、Redis、S3 的签名）都由 akit 用 Rust 在 akio 之上实现，不链接任何驱动。

默认关闭：没有 `sync` 时，不建立任何连接，也不向磁盘写任何东西。

本页讲解概念、每个连接器及一份能加载的配置、每个源对其服务器的要求、类型如何在系统之间转换、变换与编解码器、插件、
批处理作业、Admin API、`akit sync` 和控制台、指标与死信、流水线的运维，以及四个[完整示例](#示例)。
[配置参考](../reference/config.zh-CN.md#cfg-sync)列出所有字段；akit 与 fit 的不同之处集中在[最后](#akit-与-fit-的不同之处)。

## 第一条流水线

`generate` 生成涵盖所有值类型的编号记录，`stdout` 把它们打印出来，所以这个配置在哪里都能运行：

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines trial {
		mode once
		source generate { records 1000; tx_size 10 }
		sinks out { sink stdout }
	}
}
```

`akit sync run -c akit.conf trial` 单独运行它，并以其结果退出；`akit run` 则在提供配置中其他服务的同时运行它。一条做
实际工作的流水线，把日志文件发送到 Elasticsearch：

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines app-logs {
		source file { paths /var/log/app/*.log; codec json }
		sinks search {
			sink elasticsearch {
				urls https://es1:9200 https://es2:9200
				username akit
				password_env ES_PASSWORD
				index app-logs-{yyyy.MM.dd}
			}
			batch { max_records 1000; max_wait 1s }
		}
	}
}
```

## 概念

### 记录

每个源产生、每个目标接收的都是同一种记录，因此任何连接器的类型都不会泄漏到另一个连接器：

| 部分 | 内容 |
| --- | --- |
| `source` | 读到它的连接器：`mysql`、`postgres`、`file` …… |
| `namespace` | 它来自哪里：`db.table`、`schema.table`、索引、集合、文件路径、主题 |
| `op` | `insert`、`update`、`delete`、`ddl`（模式变更，只报告）或 `message`（一行、一个事件） |
| `key` | 标识这一行的东西：主键各列组成的 map、文档的 `_id`、消息的键 |
| `before`、`after` | 变更前后的行，均为类型化的值；删除只有 `before`（或只有键） |
| `commit_time` | 源提交它的时间，源知道时才有 |
| `tx` | 所属事务的 ID，以及它是否为该事务的第一条或最后一条记录 |
| `position` | 源在它之后继续读的位置：不透明的 JSON，由源自己定义 |

值的类型有 null、bool、int、uint、float、decimal（以文本保存，从不舍入）、string、bytes、time（带时区偏移）、date、
JSON、array 和 map，map 保持字段顺序，就像行保持列的顺序。变换、插件、`stdout` 目标和死信看到的是记录的规范 JSON
（与 fit 的相同），它能无损往返每种类型：null、布尔、字符串和数组用 JSON 自身的形式，其他类型都写成一个以类型命名的
单成员对象。

```json not-config
{"source": "mysql", "namespace": "shop.orders", "op": "update",
 "key": {"map": {"id": {"int": 7}}},
 "before": {"map": {"id": {"int": 7}, "status": "paid", "total": {"decimal": "12.30"}}},
 "after": {"map": {"id": {"int": 7}, "status": "shipped", "total": {"decimal": "12.30"},
   "shipped_at": {"time": "2026-11-09T08:00:00.123456Z"}}},
 "commit_time": "2026-11-09T08:00:00Z", "tx": {"id": "3E11FA47-71CA-11E1-9E33-C80AA9429562:23", "first": true, "last": true}}
```

### 流水线

一条流水线由一个源、按顺序的变换和一个或多个目标组成，有一个检查点。源把记录送入队列；每条记录依次经过变换，变换可以
修改、丢弃或拆分它；每个目标按顺序接收每条记录，按自己的批次写入，写完一批就确认这一批。目标只在同一个键的记录保持顺序
的前提下并行写不同的键。

- **处处有界。** `queue` 以记录数（10,000）和字节数（64 MiB）限制已读取但尚未被所有目标确认的记录：超过时源等待，
  所以慢目标让源变慢，而不是让内存增长。每个目标的 `batch` 在达到 `max_records`（500）、`max_bytes`（4 MiB）或第一条
  记录到达后 `max_wait`（1s）时结束，以先到者为准。
- **不占用 akio 的 I/O 线程。** 每条流水线运行在自己的几个线程上：它的主循环、源、经过各变换的分发器、每个目标一个，
  以及检查点一个。以 HTTP 访问的系统（Elasticsearch、ClickHouse、Doris、Loki、OTLP、S3、InfluxDB、TDengine、Qdrant、
  Milvus、`http` 目标、`embed`）经 akio 的异步 HTTP 客户端访问；数据库和消息中间件经由 akio 拨号并服务的连接
  （`akit-sync-net`）访问，流水线的线程像阻塞调用一样读写它们，从不占用 I/O 线程。
- **流或一次。** `mode stream`（默认）一直跟随源；`mode once` 读到源的末尾就停：即[批处理作业](#批处理作业)。
- **重载。** 重载会启动新增的流水线，停止移除的流水线（各自先写完手中的记录和检查点），只重启设置改变了的流水线；其余的
  不受影响地继续运行。

### 检查点

流水线的检查点是 `<state_dir>/<name>.json`：所有目标都已确认、且结束一个源事务的最后一条记录的位置，从不落在事务内部，
也从不越过尚未确认的记录。它至多每 `checkpoint_interval`（5s）写一次，并在流水线停止时写，先写临时文件，同步后改名就位；
流水线从它开始。无法解析的检查点文件会让流水线无法启动，而不是让它从头开始。

服务器为其读者保留数据的源，只在文件已保存位置之后才被告知该位置：PostgreSQL 的复制槽被告知某个 LSN 后，服务器就会
丢弃其之前的 WAL，所以只在检查点保存之后才告知。Kafka 的 offset、Pulsar 的消息 ID、Redis 的条目 ID 和 MongoDB 的
resume token 也保存在检查点中：akit 不加入消费者组，也不向 broker 提交任何东西。

一条流水线只在一个 akit 上运行：它的检查点是本地文件。把流水线移到另一个 akit，或在 fit 与 akit 之间迁移，就是（在流水线
停止时）移动它的文件。

**谱系。** 检查点还保存一个谱系（lineage）：流水线首次启动时生成的随机 ID，重置检查点、手动设置位置和新的作业（从头再跑
的作业）都会生成新的；重启保留它。服务器会丢弃按位置命名、已收到过的内容的目标，把它放进名字里：`doris` 的 label 和
`http` 的 `Idempotency-Key`，这样重置后重新读取的记录会再次写入，而不会被当作重复丢弃（见[投递保证](#投递保证)）。
没有谱系的检查点（由较早的 fit 保存）保持没有谱系，其目标的名字保持原样，直到它被重置。

**安静的表。** 源的位置随它自己的表的记录移动。从繁忙的日志（binlog、WAL、SQL Server 的变更表）读取一张安静的表时，
检查点会停在旧位置而服务器继续向前；服务器丢弃了那段日志之后（binlog 被清理、CDC 的清理保留期已过）重启，就会失败并
要求快照，尽管这张表什么都没丢。所以 `mysql`、`postgres` 和 `mssql` 源在读过一段其他表的变更后，会交出只含位置的记录：
每条在它之前的记录写完后推进检查点，任何变换和目标都看不到它，也不计入读取或写入的记录数。`postgres` 源还会在事务之间
把位置告诉复制槽，使服务器不必为其他表保留 WAL。

### 投递保证

**至少一次。** 崩溃、重启或 `kill -9` 之后，最后一个检查点之后的记录会被再读一遍、再写一遍；它之前的什么都不会丢，因为
检查点从不越过所有目标都已拥有的内容。所以目标以幂等方式写入，重放后收敛到同一状态：

| 目标 | 再次写入的记录会怎样 |
| --- | --- |
| `mysql`、`postgres` | 按键 upsert 和删除：同样的行 |
| `mongo` | 按 `_id` upsert 和删除：同样的文档 |
| `elasticsearch` | 按由键生成的 `_id` 索引和删除：同样的文档（没有键的记录由集群生成 `_id`，重放会重复） |
| `clickhouse` | 同样的记录有同样的去重令牌：服务器丢弃这次插入；否则 `ReplacingMergeTree` 按版本保留行 |
| `doris` | 同样的记录（同一谱系下）有同样的 label：服务器以已加载为由拒绝这次加载；否则唯一键或主键表按键保留行 |
| `loki` | 同样的条目（流、时间、行）只保存一份；没有时间的行取写入时的时间，会再保存一次 |
| `mssql` | 按键 upsert（`MERGE`）和删除：同样的行 |
| `redis` | 同样的键；`entry_id key` 时，流条目因已存在而被拒绝 |
| `s3` | 同一批次生成同一个对象，覆盖自身；重放时切成别的批次会生成别的对象 |
| `influxdb`、`tdengine` | 同一个点：序列（子表）和时间，覆盖自身；删除被略过 |
| `qdrant`、`milvus` | 按由键生成的 ID upsert 和删除：同样的点和实体 |
| `nats` | 同样的记录有同样的 `Nats-Msg-Id`：流的去重窗口（默认 2 分钟）把它丢弃 |
| `pulsar` | 同样的记录有同样的 `fit-id` 属性：`dedup read_back` 时，生产者近期已存储的记录被丢弃 |
| `rabbitmq` | 再次发布，`message_id` 相同，消费者可据此丢弃 |
| `kafka`、`http`、`otlp_logs`、`mqtt`、`file`、`stdout` | 再写一次：Kafka 的生产者不是幂等的，OTLP 和 MQTT 也不是；`http` 对同样的记录（同一谱系下）发送同样的 `Idempotency-Key` |

**记录 ID。** `nats`、`pulsar` 和 `rabbitmq` 目标给每条记录一个 ID（`Nats-Msg-Id`、`fit-id`、`message_id`），
`http` 的 `Idempotency-Key`、`doris` 的 label 和 `s3` 的对象名也以同样方式、按 fit 的做法生成，所以再次写入的记录能被
认出来，即使最先写入它的是 fit。源若对每条记录有自己的名字，且不论一次运行如何读取都相同，就把这个名字作为记录的来源
（origin）：`kafka` 是主题、分区和 offset；`pulsar` 是分区和消息 ID；`nats` 是流序号；`rabbitmq` 是流队列的 offset；
`mysql` 是事务的 GTID（或 binlog 文件和偏移）及该行在事务中的位置；`postgres` 是提交 LSN 及变更的位置；`mssql`（CDC）
是事务的 LSN 及变更的位置；`mongo` 是 resume token。于是 ID 跟随记录而不是位置：崩溃后重放的记录得到原来的 ID，不论
这次运行以什么顺序遇到各个分区。来源生成的 ID 还包含流水线的名字，所以两条源给出相同来源的流水线写入同一个流时，不会把
对方的记录当作重复。没有来源的记录（队列的消息、MQTT、文件、快照、变更跟踪）按它所在或之后的位置及与该位置的距离命名，
源在同一位置再次读到这条记录时名字相同。`doris` 的 label 和 `http` 的键还包含检查点的谱系，所以重置后重新读取的记录会再次
被接受；记录 ID 和 `s3` 的对象名不包含：重置后消息还是同一条消息，消费者可以丢弃，再次写入的对象覆盖自身。

**事务保持完整。** 检查点从不落在源事务内部；同一事务的记录带着它的 ID，`mysql`、`postgres` 和 `mssql` 目标把每个
源事务写成自己的一个事务（`transactions source`），所以目标的读者永远看不到半个事务。

**按键保持顺序**，从源到每个目标：目标可以并行写不同的键（作业的写入器），但同一个键从不乱序。

**恰好一次**写入 MySQL、MariaDB、TiDB、PostgreSQL 和 SQL Server：`checkpoint sink` 时，位置还会写入目标的一张表
（`checkpoint_table`，默认 `_akit_sync_checkpoints`），与它覆盖的记录在同一个事务中，流水线启动时优先于文件读回。
这样，目标提交与文件下一次写检查点之间的崩溃不会让任何记录写两次。前提是流水线的每个目标都保存检查点，且位置相同：
旁边有别种目标的流水线会退回到文件，至少一次。仍可能写两次的情况：大于 MySQL 目标 `max_transaction_bytes` 的源事务
（分段提交），以及分块读取的作业（它只依据文件）。重置、手动设置位置和新的作业会开始新的谱系，所以目标中较旧的位置
不会撤销它们；删除流水线在表中的那一行及其文件，就从头开始。只含位置的记录（见[检查点](#检查点)）会让文件越过目标
保存的位置，而目标并不写入它们：文件也保存那个位置（`wrote`），目标保存的正是它时，流水线从文件的位置开始。fit 的表名是
`_fit_sync_checkpoints`：从 fit 迁来的流水线设置 `checkpoint_table _fit_sync_checkpoints` 即可保持原位。

### 错误与重试

写入失败时会重试，共 `retry.max_attempts`（5）次，等待时间从 `retry.backoff`（200ms）加倍到 `retry.max_backoff`
（30s），从失败的那条记录开始。目标区分它永久拒绝的记录（映射错误、约束、值太长）和可能过去的错误（连接断开、429、
死锁），前者立即交给 `on_error`。仍然失败的记录，或变换处理失败的记录，按 `on_error` 处理：

- `stop`（默认）停止流水线，检查点停在该记录之前，直到它被恢复、配置改变或 akit 重启；
- `skip` 在该目标中略过它，并记一行日志；
- `dead_letter` 把它连同错误写入 `dead_letter` 目标，然后继续；配合 `dead_letters` 目标时，它们保存在 `state_dir` 中，
  可以列出和[重放](#死信)。

源失败（连接断开、服务器重启）时，流水线在同样的退避之后从检查点重启，只要它还在失败就一直如此：源总会回来。

## 连接器

每个连接器是一个独立的 crate（`crates/akit-sync-*`），各由 `akit::sync_registry` 中的一行注册到同步角色。

| 系统 | 作为源 | 作为目标 |
| --- | --- | --- |
| [文件](#文件) | `file`：跨越轮转跟踪路径和通配符，多行合并 | `file`：按编解码器或模板写行，像日志一样轮转 |
| [Elasticsearch、OpenSearch](#elasticsearch-与-opensearch) | `elasticsearch`：时间点快照，然后轮询游标字段 | `elasticsearch`：按 `_id` 的 `_bulk` |
| [ClickHouse](#clickhouse) | `clickhouse`：按键读表或查询，然后轮询游标列 | `clickhouse`：`JSONEachRow` 插入，去重，`ReplacingMergeTree` |
| [Doris、StarRocks](#doris-与-starrocks) | `doris`：经 MySQL 协议按键读表或查询，然后轮询游标列 | `doris`：Stream Load，以来源或位置作 label，删除标记 |
| [Loki](#loki) | | `loki`：推送 API，protobuf 或 JSON，按配置的字段分流 |
| [OpenTelemetry 日志](#opentelemetry-日志) | | `otlp_logs`：OTLP/HTTP 日志记录，protobuf 或 JSON |
| [HTTP](#http) | `http`：客户端 POST 到 `sync_ingest` 路由的记录 | `http`：以 NDJSON 或 JSON POST 批次 |
| [MySQL、MariaDB、TiDB](#mysqlmariadb-与-tidb) | `mysql`：以副本身份读 binlog，无锁快照 | `mysql`：upsert 和删除，保持源事务，恰好一次 |
| [经由 TiCDC 读取 TiDB](#经由-ticdc-读取-tidb) | `tidb`：某个时间戳的快照，然后从 Kafka 读 changefeed | （即 `mysql` 目标） |
| [PostgreSQL](#postgresql) | `postgres`：用 `pgoutput` 的逻辑复制，精确的快照 | `postgres`：`ON CONFLICT` upsert，`COPY`，恰好一次 |
| [SQL Server](#sql-server) | `mssql`：按 LSN 读 CDC 变更表，或变更跟踪；无锁快照 | `mssql`：`MERGE` upsert、删除、批量加载，恰好一次 |
| [MongoDB](#mongodb) | `mongo`：按 `_id` 的快照，然后读变更流 | `mongo`：按 `_id` 批量 upsert 和删除 |
| [Kafka、Redpanda](#kafka-与-redpanda) | `kafka`：从检查点中的 offset 读每个分区 | `kafka`：带键的消息，成批，压缩 |
| [MQTT](#mqtt) | `mqtt`：持久会话，QoS 1 和 2 在目标写完后确认 | `mqtt`：主题模板、QoS、是否保留 |
| [RabbitMQ](#rabbitmq) | `rabbitmq`：在目标写完后确认的队列，从检查点中的 offset 读流队列 | `rabbitmq`：持久消息，一批等待发布确认 |
| [NATS JetStream](#nats-jetstream) | `nats`：持久的拉取消费者，在目标写完后确认；核心主题 | `nats`：按 `Nats-Msg-Id` 去重的 JetStream 发布；核心 |
| [Apache Pulsar](#apache-pulsar) | `pulsar`：以 reader 从检查点中的消息 ID 读每个分区，或持久订阅 | `pulsar`：带键的消息，成批，压缩，去重 |
| [Redis、Valkey](#redis-与-valkey) | `redis`：用 `XREAD` 读流 | `redis`：`XADD`，或每条记录一个键 |
| [S3 及兼容存储](#s3-及兼容存储) | `s3`：前缀下的对象，按键的顺序，按行 | `s3`：由行组成的对象，按大小和时间滚动 |
| [InfluxDB](#influxdb) | | `influxdb`：向 InfluxDB 1、2、3 写行协议，按序列和时间 |
| [TDengine](#tdengine) | | `tdengine`：无模式写入，或 `INSERT ... USING` 超级表 |
| [Qdrant 与 Milvus](#qdrant-与-milvus) | | `qdrant`、`milvus`：按键 upsert 和删除，向量来自 `embed` |
| [插件](#插件) | `wasm`：经 akit 的 HTTP 客户端轮询的插件 | `wasm`：经它写入的插件 |
| [试用](#试用generatememory-和-stdout) | `generate` | `memory`、`stdout` |

秘密从不写在配置里：每个连接器只写出保存其密码或令牌的环境变量名（`password_env`、`token_env`、
`secret_access_key_env`、`bearer_token_env`、`api_key_env`、`headers_file`），在流水线加载时读取，所以
`akit validate` 也需要设置它。TLS 按系统根证书或 `ca_file` 校验，不能关闭；客户端证书是 `cert_file` 和 `key_file`。
每个连接器的连接都能在不写任何记录的情况下测试（[测试连接](#admin-apiakit-sync-与控制台)），`wasm` 连接器除外，
它能访问到哪里由插件决定。

模板有两种。名称模板说明记录去哪里（SQL 目标和 `doris` 的 `table`，`influxdb` 和 `tdengine` 的 `measurement` 与
`subtable`，`qdrant` 和 `milvus` 的 `collection`），写记录的命名空间 `{namespace}` 和行的字段 `{name}`。记录模板说明
记录的内容（`loki` 的标签、`otlp_logs` 的属性、`file` 目标的 `template`），写字段 `{name}` 以及记录的各部分
`{$namespace}`、`{$op}`、`{$source}`、`{$key}` 和 `{$commit_time}`，这样名为 `namespace` 的字段也能访问到。名称模板
也接受 `{$namespace}`，含义相同，所以一种写法两处通用；其他 `{$...}` 在名称模板中不指代任何东西。

### 文件

`file` 源像 Filebeat 一样跟踪文件：每隔 `scan_interval`（10s）重新匹配通配符，每个文件由设备号、inode 和文件开头的
指纹识别，所以改名会被跟随，截断后从头再读，截断前做的副本从原文件读到的位置继续读，被删除的文件先读完。一行，或一个
`multiline` 事件，经过[编解码器](#编解码器)成为记录；检查点保存每个文件的标识和偏移。上限：`max_line_bytes`（1 MiB，
更长的行被截断并计数）、`max_open_files`（256）、`max_files`（100,000）。`file` 目标经 akit 自己的日志文件按编解码器
或 `template` 写行，按 `rotate` 轮转、保留和压缩。与 akit 一样，只支持 Unix。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines orders-log {
		source file {
			paths /var/log/shop/*.log
			codec json
			multiline { start "^\\{" }
		}
		sinks archive {
			sink file {
				path /var/lib/akit/orders.jsonl
				codec json
				rotate { max_bytes 104857600; max_files 10 }
			}
		}
	}
}
```

akit 的运行用户需要对这些文件及其目录有读权限。

### Elasticsearch 与 OpenSearch

目标用 `_bulk` 写入：插入、更新和消息作为该行的 `index`，删除作为 `delete`，按由记录的键生成的 `_id`
（`{"order": 7, "line": 2}` 即 `7:2`）。`index` 为 `{namespace}`，或带提交时间日期的模板。每一项的响应决定接下来
怎么做：429 只要集群还这样回答就一直重发（让流水线等待，经由队列再让源等待），5xx 重发五次，其他拒绝则让该记录永久
失败。Elasticsearch 7.12 及以上，OpenSearch 2.4 及以上。

源经时间点（point in time）读取每个文档，然后若设了 `cursor`，每隔 `poll_interval` 轮询游标字段（更新时间、序号）
超过上次读到的值的文档。轮询看不到删除：用 `deleted_field` 指定的软删除字段保留它们。在作业中，快照按 `_id` 切片读取。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines orders-copy {
		source elasticsearch {
			urls https://old-es:9200
			username reader
			password_env ES_PASSWORD
			index orders-*
			cursor updated_at
			deleted_field deleted
		}
		sinks new {
			sink elasticsearch {
				urls https://es1:9200 https://es2:9200
				username akit
				password_env ES_PASSWORD
				index "{namespace}"
			}
		}
	}
}
```

目标的用户需要对索引有 `index` 和 `create_index`（或 `write`）权限；源的用户需要 `read` 和 `view_index_metadata`。

### ClickHouse

目标把一批中同一张表的每段连续记录用 `INSERT ... FORMAT JSONEachRow` 插入，带一个由这段记录生成的
`insert_deduplication_token`，所以再次写入的同样记录会被服务器丢弃；令牌保留 fit 的 `fit-` 前缀，使在 fit 与 akit
之间迁移的流水线仍能去重。更新和删除成为按键排序的 `ReplacingMergeTree(_version, _deleted)` 中的行，用 `FINAL` 读取时
保存每个键的最后状态。行的版本是它的提交时间（Unix 纳秒），或 `version_field` 的值；没有提交时间的记录（快照的行）版本为
0，所以它永远不会盖过变更，同一版本的行保留最后写入的那一行。表由你创建：

```sql
CREATE TABLE shop.orders (id UInt64, status String, total Decimal(12, 2),
  _version UInt64, _deleted UInt8)
ENGINE = ReplacingMergeTree(_version, _deleted) ORDER BY id
SETTINGS non_replicated_deduplication_window = 1000
```

源按 `cursor` 和 `key` 排序分页读取表或查询，然后轮询上次读到的行之后的行；从 ClickHouse 删除的行看不到，但
`deleted_column` 会读作删除。两者都接受 `username` 和 `password_env`；只有 `password_env` 而没有 `username` 会被拒绝。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines events-to-ch {
		source clickhouse {
			urls http://ch-old:8123
			username akit
			password_env CH_PASSWORD
			table app.events
			key id
			cursor updated_at
			poll_interval 10s
		}
		sinks ch {
			sink clickhouse {
				urls http://ch1:8123 http://ch2:8123
				username akit
				password_env CH_PASSWORD
				table shop.orders
			}
			batch { max_records 10000; max_wait 1s }
		}
	}
}
```

### Doris 与 StarRocks

一个连接器 `doris` 同时服务 Apache Doris（2.1 及以上）和 StarRocks（3 及以上）；`flavor` 指明系统，两者在这里的差别
只有删除列和部分更新的请求头。目标把一批中同一张表的每段连续记录经 HTTP 用 Stream Load 加载，JSON（或 CSV）行，
`label` 由这段记录首尾两条的来源生成，源没有来源时用位置生成（见[投递保证](#投递保证)）：崩溃后再次加载的同一段会因
已加载而被拒绝，所以即使在 duplicate key 表中一批也只保存一次。更新和删除需要开启 merge on write 的 unique key 模型表
（Doris）或 primary key 模型表（StarRocks）：删除是该行或其键，并把 `__DORIS_DELETE_SIGN__`（或 `__op`）设为 1。
`partial_columns` 只更新记录中有的列。

加载带 `Expect: 100-continue` 发往前端，请求体最多保留一秒，这样前端到后端的重定向先于请求体到达，请求体随后只发送
一次，发给后端。重定向连同凭据一起跟随，所以后端的地址必须是 akit 能访问到的，但从不从 https 跟随到 http，那样会把
凭据和数据明文发出；`urls` 也可以直接写后端的 HTTP 端口。因数据行被拒绝的加载会被拆分，直到找到它不能接受的那条记录：
那条交给 `on_error`，它之前的记录照常加载。

label 比表活得久：Doris 保留它们 `label_keep_max_second`（默认三天）。label 包含流水线检查点的谱系（见[检查点](#检查点)），
重置会改变它，所以为重新建好的表而重置的流水线，无需修改 `label_prefix` 就会再次加载其记录。不重置而重新建表，就需要重置，
或换一个新的 `label_prefix`，否则之前加载过的记录会因已加载而被拒绝。

源经 MySQL 协议（前端的查询端口）按 `cursor` 和 `key` 排序分页读取表或查询，然后像 clickhouse 源那样轮询上次读到的行
之后的行；从表中删除的行看不到，但 `deleted_column` 会读作删除。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines orders-to-doris {
		source mysql {
			address mysql:3306
			username akit_repl
			password_env MYSQL_PASSWORD
			server_id 4101
			tables shop.orders
		}
		sinks doris {
			sink doris {
				urls http://fe1:8030 http://fe2:8030
				username akit
				password_env DORIS_PASSWORD
				table dw.{namespace}
			}
			batch { max_records 20000; max_wait 2s }
		}
	}
	pipelines starrocks-events {
		source doris {
			address sr-fe:9030
			username akit
			password_env DORIS_PASSWORD
			table app.events
			key id
			cursor updated_at
		}
		sinks out { sink stdout }
	}
}
```

`orders-to-doris` 在 Doris 上的表：

```sql
CREATE TABLE dw.orders (id BIGINT NOT NULL, status VARCHAR(20), total DECIMAL(12, 2))
UNIQUE KEY(id) DISTRIBUTED BY HASH(id) BUCKETS 8
PROPERTIES ("enable_unique_key_merge_on_write" = "true");
```

### Loki

`loki` 目标把记录作为日志行推送到 Loki 的推送 API，用 snappy 压缩的 protobuf（与 Promtail 和 Alloy 发送的相同）或
JSON。记录的行是其 `codec` 生成的内容，默认是行编解码器，文件的行保持原样。其流的 `labels` 是记录字段的模板，默认为
`{"job": "akit", "namespace": "{$namespace}"}`：只有你写出的字段才成为标签，所以流的数量取决于这些字段值的种类，
永远不会一条记录一个流；取值种类很多的放进 `structured_metadata`（Loki 3）。一行的时间取 `timestamp_field`，否则取记录的
提交时间，否则取写入的时间。`tenant`（或 `tenant_field`）作为 `X-Scope-OrgID` 发送。每个流的条目按时间顺序发送；Loki
拒绝的请求（条目太旧、行太长）会被拆分，直到找到它拒绝的那条记录，交给 `on_error`。Loki 对流、时间和行都相同的条目只保存
一份，所以崩溃后再次写入的一批，若其记录有时间，只保存一次。连接测试推送一个没有条目的流，Loki 什么都不保存，所以只能
推送不能查询的凭据也能通过。

### OpenTelemetry 日志

`otlp_logs` 目标把记录作为 OpenTelemetry 日志记录经 OTLP/HTTP（`/v1/logs`）导出到 OpenTelemetry Collector 或任何
OTLP 接收端，protobuf 或 JSON，gzip 压缩。资源带有 `service.name`（即 `service_name`，其默认值保持 fit 的 `fit`，这是
akit v1 配置所承诺的）和 `service.version`（akit 的版本），以及由记录字段模板生成的 `resource` 属性，作用域为 `akit`；
日志记录的正文是其 `codec` 生成的行，或作为类型化 map 的整行（`body row`），时间取 `timestamp_field` 或提交时间，严重性
取 `severity_field`，`attributes` 为模板（默认 `akit.namespace` 和 `akit.op`）。`headers_file` 让厂商的密钥不出现在
配置中。OTLP 没有去重：崩溃后再次写入的一批会再导出一次。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines app-logs {
		source file { paths /var/log/app/*.log }
		sinks loki {
			sink loki {
				urls http://loki:3100
				labels { job app; host web1 }
			}
			batch { max_wait 1s }
		}
		sinks otel {
			sink otlp_logs {
				urls http://collector:4318
				service_name app
				resource { host.name web1 }
			}
			batch { max_wait 1s }
		}
	}
}
```

### HTTP

`http` 源接收客户端 POST 到处理器为 [`sync_ingest`](../reference/config.zh-CN.md#cfg-routes-handler-sync-ingest-params)
的路由上的记录：JSON、NDJSON，或经编解码器的任何格式。所有目标都拿到其记录后，请求得到 `200`；流水线没有运行或其待处理
请求已满时得到 `503` 和 `Retry-After`；无法读取的请求体得到 `400`，其中什么都不写入。一直重发直到得到 `200` 的客户端不会
丢失任何东西。处理器从不阻塞 I/O 线程：请求被挂起，等待其记录被确认。能访问这个路由的任何人都能写入流水线，所以请在它
之前放一个认证中间件。

`http` 目标把每批以 NDJSON 或 JSON 数组 POST 出去，带一个 `Idempotency-Key`：同样的记录再次发送时相同，检查点重置后
（其谱系）则是新的；`2xx` 表示确认，`5xx`、`408`、`429` 和超时会重试，其他响应让这些记录永久失败。

```fit
listener web :8080 http/1.1 h2c

route ingest {
	match { path /ingest/events }
	middleware basic_auth {
		users {
			username collector
			password_hash $2a$10$gkDJyGagxp1q7R24F0rSjulsgZOFL55Zm6JK2RcxTCLDk23szhZA2
		}
	}
	handler sync_ingest { pipeline events; timeout 10s }
}

sync {
	state_dir /var/lib/akit/sync
	pipelines events {
		source http { namespace events; max_pending_requests 256 }
		transforms key { fields event_id }
		sinks collector {
			sink http {
				url https://collector.example.com/v1/events
				bearer_token_env COLLECTOR_TOKEN
				format ndjson
			}
		}
	}
}
```

### MySQL、MariaDB 与 TiDB

`mysql` 目标写入 MySQL 5.7 及以上、MariaDB 10.11 及以上和 TiDB：插入、更新和消息用 `INSERT ... ON DUPLICATE KEY
UPDATE`，删除按键的各列，一批中同一张表的每段连续记录一条多行语句。`transactions source`（默认）把每个源事务写成服务器
的一个事务，批次在事务中间结束时让事务跨批次保持打开；`transactions batch` 把几个合在一起。`ddl report`（默认）把 DDL
记录写进日志而不执行；`ddl stop` 让它们失败，于是 `on_error stop` 会停下流水线，等人去修改表。`checkpoint sink`
提供[恰好一次](#投递保证)。对 TiDB，事务受 `max_transaction_bytes` 限制（16 MiB；对 MySQL 和 MariaDB 为 256 MiB），
`AUTO_RANDOM` 列取源的值。表由你创建，每张都要在记录的键列上有主键或唯一键；会话的时区为 UTC。数据行以文本语句发送，
值按会话的 `sql_mode` 转义成字面量；在作业中，`job.max_parallel` 个写入器各有自己的连接。

`mysql` 源以副本身份跟随 MySQL 5.7 及以上或 MariaDB 10.11 及以上，以自己的 `server_id` 注册；启动时检查 binlog 是否
开启（`log_bin`），且为 `binlog_format = ROW` 和 `binlog_row_image = FULL`。`tables` 指定（`db.table` 形式的通配符，
省略时为系统库以外的所有表）且未被 `exclude` 排除的表的每个插入、更新和删除，成为命名空间为 `db.table` 的记录，以主键
各列（或 `keys` 指定的列）为键；改变了键的更新表现为删除旧键再插入。列名在服务器写入 binlog 时取自 binlog
（`binlog_row_metadata = FULL`），否则取自 `information_schema`，每次 DDL 之后重新读取。所读表的 DDL（`CREATE`、
`ALTER`、`DROP`、`RENAME`、`TRUNCATE`）成为 `ddl` 记录，带有 `statement` 和 `database`，SQL 目标只报告而不执行。

记录按提交顺序一个事务一个事务地到来，带有事务的 GTID（或 binlog 文件和偏移）和提交时间。位置在每个事务结束处，形如
`{"gtids": "...", "file": "mysql-bin.000042", "pos": 1234}`：服务器有 GTID 时（MySQL 的 `gtid_mode = ON`、MariaDB 的
GTID）按 GTID 续读，否则按文件和偏移。流被切断时（如服务器重启），从最后交出的事务处重读。服务器已清理其 binlog 的位置
会让流水线停止，错误信息说明需要新的快照。

`snapshot initial`（默认）时，没有检查点的流水线先读表中的行，再读 binlog；`always` 在源每次启动时都读；`never` 只读
binlog，从检查点或从现在开始。先无锁地读 binlog 的位置，再按键读每张表，每次查询 `batch_size`（1,000）行，每次查询在
一个带一致性快照的 `REPEATABLE READ` 事务中；然后从那个位置开始读流，所以期间的变更会再来一次，按键写入的目标随之收敛。
中断的快照从最后保存的键之后继续；没有主键的表会被拒绝，除非 `keys` 指定了一个。在作业（`mode once`）中只读快照，每张表
按键切成 `chunk_rows`（100,000）行一块。源报告的延迟是服务器在其位置之后保存的 binlog 字节数，`heartbeat`（10s）表明
已追上时为零。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines shop-replica {
		source mysql {
			address mysql.internal:3306
			username akit_repl
			password_env MYSQL_PASSWORD
			tls true
			server_id 4101
			tables shop.*
			snapshot initial
		}
		sinks replica {
			sink mysql {
				address replica.internal:3306
				username akit_sync
				password_env MYSQL_PASSWORD
				tls true
				checkpoint sink
				database shop
			}
			batch { max_records 500; max_wait 200ms }
		}
	}
}
```

### 经由 TiCDC 读取 TiDB

`tidb` 源经 MySQL 协议在一个时间戳读取 `tables` 的快照，然后读取 TiCDC changefeed 在其后写入 Kafka 的变更
（`protocol canal-json`，创建时带 `enable-tidb-extension=true`，或 `simple`），略过在快照时或之前提交的变更。其 `kafka`
接受 `kafka` 源的参数，但 `codec` 除外，它由 `protocol` 决定。TiDB 作为目标就是 `mysql` 目标。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines tidb-to-pg {
		source tidb {
			address tidb:4000
			username akit_sync
			password_env TIDB_PASSWORD
			tables shop.orders shop.order_items
			protocol canal-json
			kafka { brokers kafka-1:9092; topics ticdc-shop }
		}
		sinks pg {
			sink postgres {
				address pg:5432
				user akit
				password_env PG_PASSWORD
				database replica
			}
		}
	}
}
```

changefeed 必须在拍快照之前就存在，其主题必须保留此后的消息，快照必须在 `tidb_gc_life_time` 之内读完。

### PostgreSQL

`postgres` 源以逻辑副本身份跟随 PostgreSQL 13 到 17：`publication` 指定表，`slot` 让服务器保留 WAL 直到 akit 确认，
流用内置的 `pgoutput` 读取。`create true` 时会创建缺失的 publication（`FOR TABLE` 这些 `tables`）和复制槽；之后两者都
不会被修改或删除。`snapshot initial`（默认）时，没有检查点的流水线先从复制槽导出的快照读取每一行，按 `chunk_rows` 分块，
每次 `snapshot_parallel` 块，流从恰好那一点开始：没有变更既在快照中又在流中，也没有变更两边都不在；`snapshot never` 只读流。
记录按提交顺序一个事务一个事务地到来；只有当每个目标都拿到某个 LSN 且检查点已保存后，才把它告诉复制槽。服务器以流式
发送的大事务在提交前暂存到 `spool_dir`。复制槽的延迟会报告，超过 `lag_warning`（1 GiB）时写日志：停止的流水线会让服务器
一直保留 WAL。

`postgres` 目标用 `INSERT ... ON CONFLICT (key) DO UPDATE` upsert，按键删除，每段最多 `max_statement_rows` 行一条语句，
`copy_min_rows`（100）行及以上的一段 upsert 用 `COPY` 写入临时表，再用一条语句合并。`table` 为 `{namespace}`，在第一个
点处拆成模式和表，所以 MySQL 源的 `shop.orders` 就是模式 `shop` 中的表 `orders`。`transactions batch`（默认）或
`source`；`checkpoint sink` 提供[恰好一次](#投递保证)，并让 `source` 成为默认。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines orders-out {
		source postgres {
			address db.internal:5432
			user repl
			password_env PG_PASSWORD
			database shop
			create true
			publication akit_orders
			slot akit_orders
			tables public.orders public.order_items
		}
		sinks copy {
			sink postgres {
				address replica.internal:5432
				user sync
				password_env PG_PASSWORD
				database shop
				checkpoint sink
			}
			batch { max_records 1000 }
		}
	}
}
```

两者默认使用 `sslmode verify-full` 的 TLS（还有 `verify-ca`、`require`、`disable`）和 SCRAM-SHA-256，服务器提供时使用
通道绑定；MD5 和明文密码会被拒绝。流水线永久移除时，请删除复制槽（`SELECT pg_drop_replication_slot('akit_orders')`）。

### SQL Server

`mssql` 源经 CDC 变更表跟随 SQL Server 2016 及以上（测试过 2019 和 2022），变更表由 SQL Server 代理的捕获作业从事务
日志填充。`snapshot initial`（默认）时，没有检查点的流水线先读 CDC 的最高 LSN，再按键读表的每一行，每次 `batch_size`
（1000）行，数据库允许时（`ALLOW_SNAPSHOT_ISOLATION ON`）每批在一个快照隔离的事务中，否则为读已提交；然后变更从那个 LSN
开始，所以快照期间的变更会再来一次，与 MySQL 源相同。追上之后每隔 `poll_interval`（500ms）轮询变更表，一次最多
`window_transactions`（1000）个事务，每个事务的变更跨表按服务器产生的顺序一起交出：更新带前后两行（键也可能改变），删除带
它删掉的行，CDC 记录在 `cdc.ddl_history` 中的 DDL 成为 `ddl` 记录。检查点是每个目标都已拥有的最后一个事务的 LSN。变更
行数超过 `window_rows`（10000）的窗口会缩小后重读，单个更大的事务分页读取。记录的命名空间为 `schema.table`，以主键（或
启用 CDC 时指定的唯一索引，或 `keys`）为键。

`tables` 中写全名的表必须已被捕获，否则流水线失败，错误中给出捕获它的 `sys.sp_cdc_enable_table` 调用；`dbo.*` 这样的
通配符匹配已捕获的表，流水线运行期间 CDC 开始捕获的表会先整表读取，再跟随。一张表的第二个捕获实例（模式变更后创建，带
新的列）从其起点开始跟随，较旧的实例读到那里为止；流水线运行期间较旧的实例被删除、而它尚未读到较新实例起点之前的变更时，
流水线停止并要求新的快照；不再被捕获的表记一行日志，不再读取。早于 CDC 清理所保留范围（默认三天）的检查点会让流水线停止：
需要新的快照。报告的延迟是位置之后 `cdc.lsn_time_mapping` 中的事务数（`mode change_tracking` 时为版本数）。
`mode change_tracking` 改读 SQL Server 的变更跟踪，对服务器更轻：自检查点中的版本以来改变的键，每行按当时的样子读回
（行不在了就是删除），一次轮询中所有表的变更为一个事务；两次轮询之间的变更合并为最后一次，更新没有变更前的行。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines orders-from-mssql {
		source mssql {
			address mssql.internal:1433
			username akit_cdc
			password_env MSSQL_PASSWORD
			database shop
			tables dbo.orders sales.*
			ca_file certs/ca.pem
		}
		sinks search {
			sink elasticsearch { urls https://es:9200; username akit; password_env ES_PASSWORD }
		}
	}
}
```

连接默认使用 TLS（`encrypt on`，在 TDS 的 pre-login 中协商，服务器证书按 `ca_file` 或系统根证书校验），TDS 8 用
`strict`（先 TLS），或 `off`。`strict` 需要 Windows 上的 SQL Server 2022 及以上、Linux 上的 2025 及以上，以及按微软
指南制作的证书；它在 SQL Server 2025 上测试过。

排序规则的代码页既不是 1252（拉丁排序规则）也不是 UTF-8 的 varchar、char 和 text 列（如 `Chinese_PRC_CI_AS` 的 936、
`Japanese_CI_AS` 的 932）按 `nvarchar` 读取，所以它们的值以文本到达目标。使用 CDC 时，请让这样的列使用数据库自己的排序
规则（或 UTF-8 排序规则）：排序规则不是数据库的那种的 varchar、char 或 text 列，其中数据库代码页没有的非 ASCII 字符会被
CDC 以问号写入变更表，这是 SQL Server 的限制。源对它经 CDC 读取的表中每个这样的列发出警告，指出表、列和两个排序规则；
连接测试也把它们列为警告，并且通过。快照读取表本身，会保留这些字符；变更跟踪读取行本身，所以两者都不会警告。

登录默认用 SQL 身份验证（`username`、`password_env`），除非 `auth` 指定了另一种，源和目标都一样：

- `method entra`，Microsoft Entra ID，用于 Azure SQL Database 和托管实例：在 TDS 的 FEDAUTH 中发送访问令牌。令牌来自
  服务主体（`tenant_id`、`client_id`，以及 `client_secret_env` 或 `client_certificate_file`，用 OAuth 的客户端凭据
  流程；另一个云用 `authority`）、主机的托管标识（`managed_identity true`，用户分配的标识用 `client_id`），或从别处获取的
  令牌（`token_env`、`token_file`，每次连接时读取）。不写 `username`；`encrypt` 不能是 `off`。未在 Azure 上测试。
- `method kerberos`，用 Kerberos 票据的 Windows 身份验证：`username` 是主体（`user` 或 `user@REALM`），其密钥来自
  `password_env` 或 `keytab_file`（只支持 AES 密钥）；领域和 KDC 来自 `realm` 和 `kdc`，或 `krb5_conf`
  （`/etc/krb5.conf`）；服务器的 SPN 为 `address` 的 `MSSQLSvc/host:port`，或 `spn`。在 MIT KDC 和 Linux 上的 SQL
  Server 2022 上测试过：服务器接受了票据，但没有 Active Directory 就没有可映射的登录名；对域中 SQL Server 的完整登录
  未测试。
- `method ntlm`，用 NTLMv2 的 Windows 身份验证，用于域外的服务器：`username` 为 `DOMAIN\user`，以及 `password_env`。
  比 Kerberos 弱（服务器未经认证，截获的交换可被离线猜测）；未在服务器上测试。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines orders-from-azure-sql {
		source mssql {
			address sql-prod.database.windows.net:1433
			database shop
			tables dbo.orders
			auth { method entra; tenant_id contoso.onmicrosoft.com; client_id 0f1e5a52-1b9e-4c1d-9e2a-6c2f3b7d8a10; client_secret_env AZURE_SQL_SECRET }
		}
		sinks search {
			sink elasticsearch { urls https://es:9200; username akit; password_env ES_PASSWORD }
		}
	}
}
```

`mssql` 目标对一批中同一张表的每段连续行，按记录的键用 `MERGE ... WITH (HOLDLOCK)` upsert（`upsert update_insert`：
先 `UPDATE`，找不到行时再 `INSERT`），按键删除；不属于源事务的（快照的）`bulk_rows`（1000）条及以上的一段插入用批量
加载（`INSERT BULK`）写入临时表再从中合并。每个源事务是服务器的一个事务（`transactions source`），或一批的合在一起
（`batch`），从不部分提交；服务器永久拒绝的语句只让它的记录失败，之前的记录已提交。`checkpoint sink` 时位置在同一事务中
写入 `checkpoint_table`，实现恰好一次。在作业中，它经 `job.max_parallel` 个写入器写入，每个有自己的连接。
`identity_insert` 把源的值写入 `IDENTITY` 列。表名由命名空间得到 `schema.table`（或 `db.schema.table`）：MySQL 源的
`shop.orders` 是模式 `shop` 的 `orders`，所以用 `route` 变换改名（`rules { match shop.*; to dbo.{rest} }`），或直接给出
一张表的名字（`dbo.{namespace}` 只适用于不含点的命名空间，如主题的）。表由你创建，在键的各列上有主键或唯一索引。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines orders-to-mssql {
		source mysql {
			address mysql:3306
			username akit_repl
			password_env MYSQL_PASSWORD
			server_id 4102
			tables shop.orders
		}
		sinks mssql {
			sink mssql {
				address mssql.internal:1433
				username akit_writer
				password_env MSSQL_PASSWORD
				database dw
				table dbo.orders
				checkpoint sink
				ca_file certs/ca.pem
			}
		}
	}
}
```

### MongoDB

`mongo` 源读取 MongoDB 6.0 及以上，副本集，或经 `mongos` 的分片集群：先按 `_id` 读集合的快照（`snapshot initial`），
再从快照之前取得的 resume token 读它们的变更流，两者重叠，使目标的 upsert 收敛。插入、更新、替换和删除成为相应种类的记录；
删除或改名的集合成为 `ddl` 记录。同一事务的变更带着它的 ID，所以检查点从不落在事务内部。oplog 不再保有的 token 需要新的
快照，错误信息会这样说。`mongo` 目标按键生成的 `_id` 写无序的批量 upsert 和删除，每个文档只写一批中的最后一条记录，使用
你设置的写关注（从不用 `w: 0`）。两者使用同样的连接参数：`uri`（其中若有密码会被拒绝）或 `hosts`、`password_env`、`tls`
和 `ca_file`；客户端名为 `akit-sync`，除非 URI 的 `appName` 另有指定。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines shop-copy {
		source mongo {
			uri "mongodb://sync@db1:27017,db2:27017,db3:27017/?replicaSet=rs0&tls=true"
			password_env MONGO_PASSWORD
			database shop
			collections orders customers
		}
		sinks archive {
			sink mongo {
				uri "mongodb://archive1:27017,archive2:27017/?replicaSet=rs1"
				username akit
				password_env MONGO_PASSWORD
				database shop_archive
				write_concern majority
			}
		}
	}
}
```

### Kafka 与 Redpanda

`kafka` 源从流水线检查点中的 offset 读取 `topics` 的每个分区（Kafka 3.x 及以上、Redpanda）：不加入消费者组，也不提交
offset，所以检查点是唯一的游标。每条消息经过 `codec`（默认 `raw`；`json`、`canal_json`、`debezium`、`ticdc_simple` 或
插件读取相应格式）；值为 null 的消息是对其键的删除。保留期已删除的检查点 offset 会让流水线停止，除非 `offset_reset` 另有
指定。报告的延迟是落后于各分区高水位的 offset 数。

`kafka` 目标把每条记录作为一条消息生产到 `topic`（`{namespace}`），以记录的键为消息键，由 Java 客户端的分区器
（murmur2）放置，所以同一个键的消息保持顺序；删除是墓碑消息；批次被压缩（`lz4`），由所有同步副本确认。TLS 以及 SASL
PLAIN、SCRAM-SHA-256 和 SCRAM-SHA-512 用于认证。客户端 ID 为 `akit-sync`。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines orders-to-search {
		source kafka {
			brokers kafka-1:9093 kafka-2:9093
			topics shop.orders
			tls true
			sasl SCRAM-SHA-512
			username akit
			password_env KAFKA_PASSWORD
			codec debezium
		}
		sinks search {
			sink elasticsearch { urls https://es:9200; username akit; password_env ES_PASSWORD }
		}
	}
}
```

### MQTT

`mqtt` 源在 MQTT broker（3.1.1 或 5：EMQX、Mosquitto、HiveMQ、VerneMQ）上以 `client_id` 命名的持久会话订阅主题过滤器，
akit 离开期间 broker 保留该会话及发给它的 QoS 1 和 2 消息（版本 5 中为 `session_expiry`，24h）。QoS 1 或 2 的消息只在
所有目标都拿到其记录后才按到达顺序确认（`PUBACK`，或 `PUBREC` 再 `PUBCOMP`），所以在目标写入某条消息之前停止或被杀掉的
流水线会从 broker 再次收到它：对幂等目标是至少一次，QoS 2 消息在一个连接内只取一次。检查点中没有续读用的位置（会话本身
就是位置），只有订阅的主题过滤器，以及版本 5 中它们的订阅标识符。从 `topics` 中去掉的过滤器在下次运行恢复会话时被退订，
broker 之前为它排队的消息被确认而不写入：版本 5 中是标识符全部属于已去掉的过滤器的消息，3.1.1 中（或消息不带标识符时）
是主题匹配某个已去掉的过滤器、且不匹配任何仍在的过滤器的消息。一条消息成为命名空间为其主题（或 `namespace`）的记录，以
主题为键，除非编解码器设置了键；没有 `codec` 时其 after 包含 `topic`、`payload`（字节）、`qos`、`retain`，以及版本 5 中
它带有的属性。在作业中，源一直读到 `idle`（5s）内没有消息为止。MQTT 没有可计数的积压，所以源不报告延迟。

`mqtt` 目标在自己的客户端 ID 的干净会话中，把每条记录以 `qos`（1）发布到 `topic`（`{namespace}`，也可用 `{key}`），
`retain` 时保留；一批的消息按顺序发出，最多 `max_inflight`（64）条未确认，broker 确认每一条后这一批才算写完。载荷是编解码器
的编码，没有编解码器时是 after 的 `payload`，所以经源和目标复制的主题逐字节不变，连同版本 5 的属性。带 `retain` 的删除是
一条空的保留消息，会清除该主题。版本 5 的 broker 永久拒绝的发布（主题名无效、未授权、包太大）立即交给 `on_error`。

两者都可以设置 `will`，akit 的连接不是由 akit 关闭而结束时，broker 会发布它，让别的客户端得知流水线已经不在；重载或停止
会关闭连接，不发布遗嘱。版本 5 中两者都可以用 SCRAM 进行增强认证（`AUTH`）：`auth_method` 为 `SCRAM-SHA-256`（或
`SCRAM-SHA-1`、`SCRAM-SHA-512`），配合 `username` 和 `password_env`，证明密码而不发送它，并校验 broker 知道密码的证明。
EMQX 5 的 SCRAM 认证器接受 `SCRAM-SHA-256` 和 `SCRAM-SHA-512`；Mosquitto 本身没有增强认证。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines sensors {
		source mqtt {
			servers emqx1:1883 emqx2:1883
			client_id akit-sensors
			topics sensors/+/temperature devices/#
			qos 1
			codec json
		}
		sinks archive {
			sink mqtt {
				servers mosquitto:8883
				tls true
				username akit
				password_env MQTT_PASSWORD
				topic archive/{namespace}
				qos 2
				retain true
			}
		}
	}
}
```

消息只在目标拿到之后才确认，所以 broker 发出而未确认的消息数限制了一批的大小：EMQX 的 `mqtt.max_inflight` 默认 32，
Mosquitto 的 `max_inflight_messages` 默认 20；把它们，以及版本 5 中源的 `receive_maximum`（128），调到目标的
`batch.max_records` 之上，或者让 `batch.max_wait` 保持较短。每条流水线需要自己的 `client_id`：同一 ID 的第二个客户端会
接管会话。

### RabbitMQ

`rabbitmq` 源经 AMQP 0-9-1 以 `prefetch`（`basic.qos`，默认 1000）消费 `queues`（经典队列和仲裁队列，RabbitMQ 3.13 和
4.x），每次投递只在所有目标都拿到其记录后才确认：队列的进度由 broker 保存，检查点中没有它，akit 停止时未确认的消息会再次
投递。`streams` 是流队列，从检查点中最后一个 offset 之后读取（没有检查点时从 `stream_start`，默认 `first`）。每个消息体
经过 `codec`（默认 `raw`）；消息记录在其 `value` 旁边保存 `exchange`、`routing_key`、`queue`、`redelivered`、`headers`
和设置了的属性，`metadata_field` 把它们放进编解码器生成的行的一个字段。记录的键是 `rabbitmq` 目标写入的 `fit-key` 头。
在作业（`mode once`）中，源在 `idle_end`（2s）内没有消息到来、且每条记录都已确认后结束。报告的延迟是队列中就绪的消息数
（每 10s 询问一次；流队列没有这个计数）。

`rabbitmq` 目标把每条记录作为一条持久消息发布到 `exchange`（省略时为默认交换机），路由键为 `routing_key`
（`{namespace}`；也可用 `{key}`），其 `message_id` 在记录每次再写入时都相同，其头为 `fit-key`、`fit-op` 和
`fit-namespace`（fit 的名字，使 fit 与 akit 能读对方的消息），并在 broker 确认整批之前一直保留这一批（发布确认）。没有
队列接收的消息让其记录失败（`unroutable error`，默认；`drop` 让 broker 丢弃它）。投递为至少一次：消费者可按 `message_id`
丢弃重复。TLS（`ca_file`、`cert_file`）、PLAIN 和 EXTERNAL 用于认证；遵守心跳，以及 broker 的内存和磁盘告警（它们让发布
最多等待 `timeout`）。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines orders-to-queue {
		source rabbitmq {
			addresses rabbit-1:5671 rabbit-2:5671
			tls true
			username akit
			password_env RABBITMQ_PASSWORD
			queues orders
			prefetch 500
			codec json
		}
		sinks archive {
			sink rabbitmq {
				addresses archive:5672
				username akit
				password_env RABBITMQ_PASSWORD
				exchange archive
				routing_key orders.{namespace}
				content_type application/json
				codec json
			}
		}
	}
}
```

### NATS JetStream

`nats` 源经持久的拉取 `consumer` 读取 JetStream 的 `stream`（nats-server 2.10 及以上），每条消息只在所有目标都拿到后才
确认，所以消息不会因崩溃而丢失：至少一次。`create_consumer` 时由 akit 创建消费者（ack 策略 all，`subjects` 作为其过滤器，
`start` 为 all 或 new，`ack_wait`、`max_ack_pending`）；流序号保存在每条记录的位置和检查点中，akit 创建的消费者丢失时，
或某次运行发现它持有已投递而未确认的消息时，会从检查点重新创建，让那些消息先按顺序再来一次。你自己的消费者从其确认下限
读取，ack 策略需要是 `explicit`。每条消息经过 `codec`（默认 `raw`）；消息记录在其 `value` 旁边保存主题、头、流、序号和
时间，`metadata_field` 把它们放进编解码器生成的行。报告的延迟是消费者的待处理消息数。`mode core` 改为订阅核心 NATS 的
`subjects`（用 `queue` 组分担），至多一次，用于遥测：akit 停机期间到达的，或到达速度超过其处理能力（`buffer`）的，都会
丢失。

`nats` 目标把每条记录作为一条消息发布到 `subject`（`{namespace}`），数据来自 `codec`，带一个由记录的来源生成的
`Nats-Msg-Id`（见[投递保证](#投递保证)），所以在流的去重窗口（`duplicate_window`，默认 2 分钟）内再次写入的一批只保存
一次；最多 `max_in_flight` 个发布同时等待流的确认，一批的每条消息都被确认后这一批才算确认。`mode core` 发布到核心 NATS，
确认只到服务器读到为止。每条消息在 `Fit-Op`、`Fit-Namespace` 和 `Fit-Key` 头（fit 的名字）中带有记录的操作、命名空间和
键，`nats` 源在编解码器没有设置键时把 `Fit-Key` 读回记录的键，所以 NATS 到 NATS 的复制保留键。

两者都连接 `servers`（会学到集群中的其他服务器，一台故障时客户端转到另一台），`tls` 时经 TLS，用令牌（`token_env`）、
用户名和密码（`username`、`password_env`）、NKey 种子（`nkey_file`）或含 JWT 及其种子的凭据文件（`creds_file`）认证。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines orders-to-search {
		source nats {
			servers nats-1:4222 nats-2:4222 nats-3:4222
			tls true
			username akit
			password_env NATS_PASSWORD
			stream ORDERS
			consumer akit-orders-to-search
			create_consumer true
			subjects orders.>
			codec json
		}
		transforms key { fields order_id }
		sinks search {
			sink elasticsearch { urls https://es:9200; username akit; password_env ES_PASSWORD }
		}
	}
}
```

### Apache Pulsar

`pulsar` 源读取 `topics` 的每个分区（Pulsar 2.10 及以上；不带前缀的名字属于 `public/default`）。默认（`mode reader`）
每个分区由一个非持久的 reader 从流水线检查点中的消息 ID 读取，所以 broker 上不保存任何东西，读到之前已被保留策略删除的
消息会丢失；`mode subscription` 经持久的 `subscription`（`exclusive` 或 `failover`）读取，所有目标都拿到记录后累积确认，
消息 ID 仍保存在检查点中，broker 再次发送的会被跳过。每条消息经过 `codec`（默认 `raw`）；消息记录还保存消息的 `topic`、
`message_id`、`properties`、`producer`、`publish_time` 和 `event_time`，设置了 `metadata_field` 时编解码器生成的行把它们
放在该字段下。值为 null 的消息是对其键的删除。不读取加密消息和分块消息。Pulsar 在一个连接上多路复用，由 broker 推送，
所以每个连接有一个自己的读线程。

`pulsar` 目标把每条记录作为一条消息发送到 `topic`（`{namespace}`），以记录的键为消息键，由 Java 客户端的默认路由器
（键的 Java 字符串哈希）放入分区，所以同一个键的消息保持顺序；删除的值为 null，用于主题压缩。一个分区的消息以 Pulsar 批次
（`max_batch_messages`、`max_batch_bytes`）发出，经过压缩（`lz4`；`zlib`、`zstd`、`snappy`），来自名为 `producer_name`
的生产者，其序列 ID 接着 broker 的继续。每条消息带有属性 `fit-id`，由记录的来源生成（见[投递保证](#投递保证)）：
`dedup read_back`（默认）时，目标在创建生产者时读回每个分区的最后 64 个条目，丢弃其中已存储的记录，所以崩溃后再次写入的
一批只保存一次（这需要消费该主题的权限；`dedup off` 全部发送）。`pulsar+ssl://` 的 URL 使用 TLS；`token_env` 用令牌认证。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines orders-to-pulsar {
		source kafka {
			brokers kafka-1:9092
			topics shop.orders
			codec debezium
		}
		sinks events {
			sink pulsar {
				url pulsar+ssl://pulsar.internal:6651
				token_env PULSAR_TOKEN
				topic shop/orders/{namespace}
				producer_name orders-to-pulsar
				codec json
			}
		}
	}
}
```

### Redis 与 Valkey

`redis` 源用 `XREAD` 从上次读到的条目 ID 读取 `streams`（不用消费者组，不确认也不删除任何东西），每个条目是由其字段组成的
`message`，`form record` 时则是 `redis` 目标写入的记录。`redis` 目标用 `XADD` 添加流条目（`entry_id key` 时 ID 取自键，
用于精确复制），或每条记录写一个键（`mode keys`：JSON 值、整条记录或哈希，可带 `ttl`），删除即删除该键。Redis 6 及以上、
Valkey；单机服务器或主节点，不支持 Redis Cluster。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines orders-cache {
		source redis {
			address redis.internal:6379
			username sync
			password_env REDIS_PASSWORD
			streams events:orders
		}
		transforms key { fields order_id }
		sinks cache {
			sink redis {
				address cache.internal:6379
				password_env REDIS_PASSWORD
				mode keys
				key order:{key}
				value hash
				ttl 24h
			}
		}
	}
}
```

### S3 及兼容存储

`s3` 目标把每一批写成一个由行组成的对象（按编解码器，可选 gzip），按其第一条记录由 `key` 模板命名，所以再次写入的一批是
同一个对象；对象按目标的 `batch` 滚动，所以请给它比默认值更大的批次。超过 1 MiB 的请求体分段流式发给服务器，而不是整个
复制一份。`s3` 源按键的顺序读取 `prefix` 下的对象，按行、分范围读取，可在对象内部续读，并每隔 `poll_interval` 重新列出
上次之后的键：键必须随对象的添加而增长，就像目标生成的键那样。AWS 不写 `endpoint`；MinIO、SeaweedFS、Ceph、R2 等兼容
存储写上。请求用 Signature Version 4 签名。akit 的 gzip 生成的压缩字节与 fit 的不同：行相同，对象名也相同。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines logs-to-s3 {
		source file { paths /var/log/app/*.log }
		queue { max_records 200000; max_bytes 268435456 }
		sinks archive {
			sink s3 {
				endpoint https://minio.internal:9000
				bucket logs
				access_key_id akit-writer
				secret_access_key_env S3_SECRET
				codec json
				gzip true
				key app/{yyyy}/{mm}/{dd}/{timestamp}-{position}{ext}
			}
			batch { max_records 100000; max_bytes 134217728; max_wait 5m }
		}
	}
}
```

目标的凭据需要对该前缀有 `s3:PutObject`；源的需要 `s3:ListBucket` 和 `s3:GetObject`。

### InfluxDB

目标把每个插入和更新写成行协议的一个点：度量（measurement）来自模板（`{namespace}`，或某个字段的值），`tags` 来自行的
字段，其余字段（或 `fields`）作为点的字段，时间取自 `time_field` 或提交时间，按 `precision` 截断。一个点由其序列（度量和
标签）和时间确定，所以再次写入的记录覆盖同一个点，更新就是这个点的新值。行协议没有删除：删除被略过（`deletes fail` 把它们
交给 `on_error`）。`api` 选择端点：`v2`（`/api/v2/write`，`org` 和 `bucket`，令牌）、`v3`（`/api/v3/write_lp`，
`database`，bearer 令牌）、`v1`（`/write`，`database` 和 `retention_policy`，用户名密码或令牌）。请求经 gzip 压缩，受
`max_request_bytes` 限制；429 或 5xx 带退避重发，服务器拒绝的点（字段类型与其列的不同）只让它的记录失败：被拒绝的请求中的
记录会逐条重发以找出它。InfluxDB 2.7 和 3 Core，以及 InfluxDB 2 的 v1 API。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines readings {
		source kafka { brokers kafka:9092; topics readings; codec json }
		sinks influx {
			sink influxdb {
				url http://influxdb:8086
				org iot
				bucket readings
				token_env INFLUX_TOKEN
				measurement "{kind}"
				tags device site
				time_field at
				precision ms
			}
			batch { max_records 5000; max_wait 1s }
		}
	}
}
```

标签只用基数有限的字段：每个标签值都是一个单独的序列。没有 `time_field` 也没有提交时间的记录取写入时的时间，重放时不会
重复这个时间。

### TDengine

目标经 taosAdapter 的 REST 接口（端口 6041）写入。`mode schemaless`（默认）把同样的行协议发到 `/influxdb/v1/write`：
度量是超级表，标签是其子表的标签，TDengine 在首次写入时创建它们及其列。`mode sql` 把
`INSERT INTO db.sub USING db.stable (tags) TAGS (...) (ts, columns) VALUES (...)` 写入你创建的超级表，子表由 `subtable`
（模板，如 `d_{device}`）命名，或由标签的哈希命名。一行由其子表和时间戳确定：再次写入时覆盖自身。`precision` 必须与数据库
的一致（默认 `ms`）。TDengine 拒绝的行（类型不匹配、语法错误）只让它的记录失败；服务器繁忙时重试。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines meters {
		source generate { namespace meters; records 1000 }
		sinks td {
			sink tdengine {
				url http://tdengine:6041
				username root
				password_env TD_PASSWORD
				database power
				mode sql
				measurement meters
				subtable "m_{id}"
				fields price count
				precision ms
			}
		}
	}
}
```

### Qdrant 与 Milvus

`qdrant` 目标把每个插入和更新 upsert 为 `collection`（模板，由你创建）中的一个点，向量取自 `vector_field`（数字数组，默认
`embedding`；命名向量用 `vector_name`），行的其余部分（或 `payload` 的字段）作为载荷，删除即删除该点。点的 ID 来自记录的
键：无符号整数或 UUID 原样使用，其他键取由其文本生成的 UUID，每次相同，也与 fit 的相同。写入等待 Qdrant 应用
（`wait=true`）；API 密钥放在 `api_key_env`。

`milvus` 目标经 RESTful API v2（Milvus 2.4 及以上、Zilliz Cloud）把行 upsert 为 `collection` 中的一个实体，其
`primary_key`（`id`）由键设置：单个整数为 `Int64`，其他键取其文本为 `VarChar`；删除按它删除。Milvus 会把 upsert 的键转换
成字段的类型，但删除的过滤条件必须以该类型写出键，所以目标在第一次删除时描述集合，并按主键的类型写出键。集合由你创建，主键
不能是 `auto_id`，行的字段（或 `fields`）必须在其模式或动态字段中。令牌放在 `token_env`，或用 `username` 和 `password_env`。

两者每批对每个键只写最后一条记录，删除和 upsert 都是，所以一个请求中不会有重复的键；429、5xx 或 Milvus 繁忙时重试，被拒绝的
实体（向量维度不同、模式中没有的字段）只让它的记录失败。

`embed` 变换计算向量：把 `fields` 的文本连起来，向兼容 OpenAI 的嵌入 API（`url`，后接 `/embeddings`）请求向量，设到
`into`（`embedding`）中。不写 `url` 时，它经本配置自己的 [`llm.proxy`](../reference/config.zh-CN.md#cfg-llm-proxy-api) 的
`api` 在回环地址上请求，配置中没有 `llm.proxy` 的 `api` 时会被拒绝。一批的文本按 `batch_records` 一个请求、同时
`max_parallel` 个请求发出，每段文本只请求一次；向量按模型、维度和文本的哈希缓存在 `cache_bytes` 之内，所以重放或只改了
其他字段的更新什么都不用请求。经 `attempts` 次仍失败的请求，或 API 拒绝的、长于 `max_text_bytes` 的文本，让其记录失败，
交给 `on_error`。删除以及没有这些字段的记录原样通过。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines docs-to-vectors {
		source postgres {
			address db.internal:5432
			user repl
			password_env PG_PASSWORD
			database app
			create true
			publication akit_docs
			slot akit_docs
			tables public.docs
		}
		transforms embed {
			url https://api.openai.com/v1
			model text-embedding-3-small
			api_key_env OPENAI_API_KEY
			fields title body
		}
		sinks qdrant {
			sink qdrant { url http://qdrant:6333; collection docs; payload id title }
			batch { max_records 256 }
		}
		sinks milvus {
			sink milvus { url http://milvus:19530; token_env MILVUS_TOKEN; collection docs; fields title embedding }
			batch { max_records 256 }
		}
	}
}
```

### 试用：generate、memory 和 stdout

`generate` 生成涵盖所有值类型的编号记录，每次相同，按 `tx_size` 组成事务，在 `records` 条之后结束（或永不结束）；
`chunk_records` 把它切块，用来试作业。`memory` 把记录保存在一个命名的 `store` 中，受 `max_records` 限制，用于测试；`stdout`
把每条记录打印为一行规范 JSON。它们就是[第一条流水线](#第一条流水线)所用的，也是试一个变换或一个目标的快捷方式：

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines try-a-job {
		mode once
		source generate { records 100000; chunk_records 10000 }
		sinks kept { sink memory { store trial; max_records 200000 } }
		job { max_parallel 4 }
	}
}
```

## 各个源对服务器的要求

| 源 | 服务器设置 | 用户的权限 |
| --- | --- | --- |
| `mysql` | 开启 `log_bin`，`binlog_format = ROW`，`binlog_row_image = FULL`；要按 GTID 续读需 `gtid_mode = ON` 和 `enforce_gtid_consistency = ON`（MySQL）；建议 `binlog_row_metadata = FULL`；binlog 保留时间长于流水线可能停止的时间（`binlog_expire_logs_seconds`） | `REPLICATION SLAVE`、`REPLICATION CLIENT` 和表的 `SELECT`；一个其他副本都没有用的 `server_id` |
| `postgres` | `wal_level = logical`；每条流水线一个空闲的 `max_replication_slots` 和 `max_wal_senders`；更新或删除会被发布的表要有主键或 `REPLICA IDENTITY` | `REPLICATION`、表的 `SELECT`，`create` 时还需创建 publication 的权限（表的所有者，`FOR ALL TABLES` 需超级用户） |
| `mongo` | 副本集或分片集群（变更流需要）；`full_document whenAvailable` 或 `full_document_before_change` 需在集合上开启 `changeStreamPreAndPostImages`；oplog 窗口长于流水线可能停止的时间 | 数据库的 `read`（所有数据库用 `readAnyDatabase`） |
| `tidb` | 在快照之前启动的写往 Kafka 的 TiCDC changefeed（`canal-json` 带 `enable-tidb-extension=true`，或 `simple`）；`tidb_gc_life_time` 长于快照 | 表的 `SELECT`；Kafka 源对该主题的权限 |
| `mssql` | 数据库和表开启 CDC（`sys.sp_cdc_enable_db`、`sys.sp_cdc_enable_table`），SQL Server 代理在运行，清理保留期长于流水线可能停止的时间（默认三天）；无锁快照需 `ALLOW_SNAPSHOT_ISOLATION ON`；`mode change_tracking` 时，数据库和表开启变更跟踪 | 表和 `cdc` 模式的 `SELECT`（`db_owner`，或传给 `sp_cdc_enable_table` 的门控角色）；变更跟踪时需表的 `VIEW CHANGE TRACKING` |
| `mqtt` | 持久会话保留足够久（EMQX 的 `session_expiry_interval`，Mosquitto 的 `persistence true` 和 `persistent_client_expiration`），并有足够空间容纳 akit 离开期间排队的消息（`max_mqueue_len`、`max_queued_messages`）；不要用 Mosquitto 的 `per_listener_settings true`，它会丢弃这些消息 | 对这些主题的订阅权限 |
| `kafka` | 保留期长于流水线可能停止的时间 | 主题的 `Describe` 和 `Read`（不需要组权限：不加入任何组） |
| `rabbitmq` | 由你创建的持久队列（经典或仲裁）或流队列；流的保留期长于流水线可能停止的时间 | 队列的 `read`（不需要 `configure`：除被动声明外不声明任何东西） |
| `nats` | 由你创建的 JetStream 流；`create_consumer` 时消费者归 akit | 发布到 `$JS.API.STREAM.INFO.<stream>`、`$JS.API.CONSUMER.*.<stream>.>`、`$JS.API.CONSUMER.MSG.NEXT.<stream>.<consumer>` 和 `$JS.ACK.<stream>.>`，订阅 `_INBOX.>` |
| `pulsar` | 保留期长于流水线可能停止的时间（`mode reader` 不在 broker 上保存任何东西） | 主题的 `consume` |
| `redis` | 流的裁剪不快于流水线的读取 | 对流的键有 `+xread`（或 `+@stream`） |
| `elasticsearch` | 每次写入都把一个游标字段设得比上次更晚（更新时间），删除用软删除字段 | 索引的 `read` 和 `view_index_metadata` |
| `clickhouse` | 一个随每次写入增长的游标列 | 表的 `SELECT` |
| `doris` | 一个随每次写入增长的游标列 | 表的 `SELECT` |
| `s3` | 随对象添加而增长的键 | `s3:ListBucket` 和 `s3:GetObject` |
| `file` | 以改名或复制加截断方式轮转 | 对文件及其目录的读权限 |

MySQL 的 `my.cnf` 和 SQL：

```ini
[mysqld]
server_id = 1
log_bin = mysql-bin
binlog_format = ROW
binlog_row_image = FULL
binlog_row_metadata = FULL
gtid_mode = ON
enforce_gtid_consistency = ON
```

```sql
CREATE USER 'akit_repl'@'%' IDENTIFIED BY '...';
GRANT REPLICATION SLAVE, REPLICATION CLIENT ON *.* TO 'akit_repl'@'%';
GRANT SELECT ON shop.* TO 'akit_repl'@'%';
```

PostgreSQL 在 `postgresql.conf` 中设置 `wal_level = logical`（需重启），然后：

```sql
CREATE ROLE repl WITH LOGIN REPLICATION PASSWORD '...';
GRANT SELECT ON public.orders, public.order_items TO repl;
CREATE PUBLICATION akit_orders FOR TABLE public.orders, public.order_items;  -- or create true
```

SQL Server 在数据库中执行，SQL Server 代理需在运行：

```sql
ALTER DATABASE shop SET ALLOW_SNAPSHOT_ISOLATION ON;
USE shop;
EXEC sys.sp_cdc_enable_db;
EXEC sys.sp_cdc_enable_table @source_schema = N'dbo', @source_name = N'orders', @role_name = N'akit_cdc_reader';
CREATE LOGIN akit_cdc WITH PASSWORD = '...';
CREATE USER akit_cdc FOR LOGIN akit_cdc;
ALTER ROLE akit_cdc_reader ADD MEMBER akit_cdc;
GRANT SELECT ON SCHEMA::dbo TO akit_cdc;
GRANT SELECT ON SCHEMA::cdc TO akit_cdc;
```

目标只需要写权限：表的 `INSERT`、`UPDATE` 和 `DELETE`（MySQL、PostgreSQL、SQL Server），`checkpoint sink` 的表还需要
`CREATE`；数据库的 `readWrite`（MongoDB）；`Write`，`create_topics` 时还需 `Create`（Kafka）；表的 `LOAD`（Doris；
StarRocks 为 `INSERT`）；交换机的 `write`（RabbitMQ）；对主题的发布权限及订阅 `_INBOX.>`（NATS）；`produce`，
`dedup read_back` 时还需 `consume`（Pulsar）。SQL 和 ClickHouse 目标中的表和索引由你创建：DDL 只报告，从不重放。

## 系统之间的类型

源把服务器的类型读成记录的值，目标把值写成其服务器的类型：

| 值 | 来自 MySQL | 来自 PostgreSQL | 来自 MongoDB | 写入 MySQL | 写入 PostgreSQL | 写入 Elasticsearch、ClickHouse、JSON |
| --- | --- | --- | --- | --- | --- | --- |
| null | `NULL` | `NULL` | null | `NULL` | `NULL` | `null` |
| bool | （`BOOL` 即 `TINYINT`：int） | `boolean` | bool | 1 或 0 | `boolean` | `true`、`false` |
| int | 有符号整数、`YEAR` | `smallint`、`integer`、`bigint`、`oid` | int32、int64 | 整数 | 整数、`numeric` | 数字 |
| uint | 无符号整数、`BIT` | | | 整数 | 整数、`numeric` | 数字 |
| float | `FLOAT`、`DOUBLE` | `real`、`double precision` | double | `FLOAT`、`DOUBLE` | `real`、`double precision` | 数字 |
| decimal | `DECIMAL` | `numeric` | decimal128 | `DECIMAL` | `numeric` | 数字 |
| string | `CHAR`、`VARCHAR`、`TEXT`、`ENUM` 和 `SET` 的名字、`TIME` | `text`、`varchar`，以及其他所有类型的服务器文本形式（`uuid`、`time`、`interval`、`inet`、枚举、范围） | string | 文本列 | `text`、`varchar`、枚举、`uuid`、`inet` …… | 字符串 |
| bytes | `BINARY`、`VARBINARY`、`BLOB`、`GEOMETRY`；不是 UTF-8 的文本 | `bytea` | 子类型 0 的 binary | 二进制列 | `bytea` | base64 |
| time | `DATETIME`、`TIMESTAMP`（UTC） | `timestamp`（UTC）、`timestamptz` | datetime（UTC） | UTC 的 `DATETIME`、`TIMESTAMP` | `timestamptz`、`timestamp` | RFC 3339 |
| date | `DATE` | `date` | | `DATE` | `date` | `YYYY-MM-DD` |
| JSON | `JSON` | `json`、`jsonb` | | `JSON`（作为文本） | `json`、`jsonb` | 文档本身 |
| array | | 数组 | array | `JSON`（作为文本） | 数组 | 数组 |
| map | | | 文档 | `JSON`（作为文本） | `json`、`jsonb` | 对象 |

MongoDB 中没有对应类型的值（ObjectId、时间戳、正则表达式、其他子类型的 binary 等）保存为带标记的 map，按 MongoDB 扩展 JSON
的名字命名，如 `{"$oid": "..."}`，这样 `mongo` 目标能把它们原样写回；MongoDB 目标把 int 写成 int64，decimal 写成
decimal128（精确，否则记录失败），时间和日期写成精确到毫秒的 datetime。不是 UTF-8 的字符串（latin1 列的字节）成为 bytes，
因为 Rust 的字符串只能保存 UTF-8。ClickHouse 把 decimal 写成数字，用 `best_effort` 读取时间；Kafka、HTTP、S3 和文件
目标写的是其编解码器生成的内容。目标需要别的类型时，`cast` 变换在这些类型之间转换字段。

## 变换

`transforms` 按顺序修改发往目标途中的记录：`filter` 按命名空间、操作和字段值保留或丢弃记录；`route` 改写命名空间（表到
索引、主题）；`fields` 展开、嵌套、改名、删除、保留和设置字段；`key` 由字段构建键；`cast` 转换类型；`mask` 把字段替换为带
密钥的 HMAC-SHA256、SHA-256 或 null；`envelope` 把一个变更做成文档（扁平带元数据、前后两行，或 Debezium 的格式）；`embed`
设置由嵌入 API 从文本字段算出的向量（[Qdrant 与 Milvus](#qdrant-与-milvus)）；`wasm` 运行[插件](#插件)。删除在所有变换中
都保留其键：若 `key` 依据的字段被它之前的变换移除，配置会被拒绝。不论多少个变换修改记录，一条记录只复制一次。
[配置参考](../reference/config.zh-CN.md#cfg-sync-pipelines-transforms)列出每个变换的参数。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines shop {
		source generate { namespace shop.orders; records 100 }
		transforms filter { namespaces shop.*; exclude_namespaces shop.tmp_* }
		transforms route { rules { match shop.*; to shop-{rest} } }
		transforms key { fields id; format join }
		transforms mask { fields name; key_env SYNC_MASK_KEY }
		transforms envelope { meta { deleted __deleted }; deletes rewrite }
		sinks out { sink stdout }
	}
}
```

`mask` 的 HMAC 密钥在流水线加载时从 `key_env` 指定的变量读取，所以 `akit validate` 也需要它。

### 编解码器

编解码器把源读到的字节（文件的行、Kafka 消息、HTTP 请求体、S3 对象）变成记录，把记录变成目标写出的字节：`line`（默认）、
`json`、`csv`、`raw`、`canal_json`（Canal 和 TiCDC 的）、`debezium`（读取时按事件的 schema 定类型，写出时不带 schema）、
`ticdc_simple`（读取），以及 `wasm`。接受编解码器的每个连接器都接受全部这些（`file`、`kafka`、`pulsar`、`nats`、
`rabbitmq`、`mqtt`、`http`、`s3`、`loki`、`otlp_logs`）；它们的字节与 fit 的相同，已与 fit 自己的编解码器对照过，只有
Debezium 事件中连接器的名字是 `akit`。编解码器拒绝的行仍会成为一条记录，保存这一行和错误，所以读到的东西不会丢。

## 插件

内置连接器覆盖不到的，就用 WebAssembly 插件：由 akio-wasm 在实例池上运行的 WASI reactor，从不在 I/O 线程上：`wasm`
变换（处理每一批：丢弃、修改、拆分、路由）、`wasm` 编解码器（你自己的格式）、`wasm` 源（从检查点开始轮询某个 API）和
`wasm` 目标（写入每一批）。记录以 fit 的二进制形式（长度加标记）传递，基于 guest 包构建的插件接受这种形式；不要求它的插件
则收到记录的规范 JSON。源和目标唯一的出口是 akit 的 HTTP 客户端，只能访问 `allow_hosts` 列出的主机（不跟随重定向），以及
休眠：没有套接字；变换不能访问任何东西。每个插件运行在 `instances` 个各自拥有内存的实例上，受 `max_memory_bytes` 和
`timeout` 限制；陷入 trap 或超出限制的调用让其记录失败，交给 `on_error`，其实例被重新创建。

其 ABI 即 fit 的，名称改名，就像 akit 的请求插件那样（[WebAssembly 插件](wasm.zh-CN.md#akit-的-abi)）：宿主模块
`akit_sync`（fit 的 `fit_sync`）与 `akit` 并存，导出 `akit_sync_transform`、`akit_sync_decode`、`akit_sync_encode`、
`akit_sync_poll`、`akit_sync_write` 和 `akit_sync_form`（fit 的 `fit_sync_*`）。按 fit 的名字构建的插件不会被读取：
请用 fit 的 guest 包（`plugin/wasm/guest`）重新构建，把其中的 `//go:wasmexport fit_` 和 `//go:wasmimport fit` / `fit_sync`
改名为 `akit_`、`akit` 和 `akit_sync`，就像 `tools/plugin-guest.sh` 为 akit 自己的测试插件所做的那样。一个丢弃测试账号的
变换，用 Go 基于该包编写：

```go
//go:build wasip1

package main

import (
	"strings"

	"github.com/lesismal/fit/plugin/wasm/guest"
)

func init() {
	guest.OnTransform(func(batch []guest.Record) error {
		for i := range batch {
			row, err := guest.ParseRow(batch[i].After)
			if err != nil {
				guest.Fail(i, err.Error())
				continue
			}
			v, _ := row.Get("email")
			if email, _ := guest.AsString(v); strings.HasSuffix(email, "@example.test") {
				continue // dropped: nothing emitted for it
			}
			guest.Emit(i, &batch[i])
		}
		return nil
	})
}

func main() {}
```

用 `GOOS=wasip1 GOARCH=wasm go build -buildmode=c-shared -o users.wasm` 构建后，以
`transforms wasm { path /etc/akit/plugins/users.wasm; config "{}" }` 运行；[WASM 变换示例](#wasm-变换)给出围绕它的完整
流水线。

## 批处理作业

`mode once` 的流水线是批处理作业，就像 DataX 运行的那样：把源读到末尾，写好检查点后停止。能切分快照的源按块读取，每次
`job.max_parallel`（4，最多 256）块：`mysql`、`postgres` 和 `mssql` 按每张表的键的范围，`mongo` 按 `_id` 范围，`elasticsearch`
按 `_id` 切片，`clickhouse` 按其键的 `chunk_rows`，`generate` 按 `chunk_records`。能同时写入的每个目标得到同样多的写入器，
同一个键总去同一个写入器：`mysql`、`postgres`、`mssql`、`mongo`、`elasticsearch`、`clickhouse`、`http`、`s3`、`influxdb`、
`tdengine`、`qdrant`、`milvus` 和 `memory`。检查点保存作业的进度，所以被崩溃或重启打断的作业从已完成的块之后继续。完成的
作业在 akit 重启时不会再运行；`job.schedule`（cron 的五个字段或 `@daily`，按 `job.time_zone`）再次启动它，每次都是新的
作业，从不叠在仍在运行的那次之上；夏令时跳过的时刻不运行，错过的时刻也不补。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines nightly-copy {
		mode once
		source postgres {
			address db.internal:5432
			user reader
			password_env PG_PASSWORD
			database shop
			publication akit_orders
			slot akit_orders
			tables public.orders
		}
		sinks warehouse {
			sink clickhouse { urls http://ch1:8123; username akit; password_env CH_PASSWORD; table shop.orders }
			batch { max_records 10000 }
		}
		job { max_parallel 8; schedule "0 3 * * *"; time_zone Asia/Shanghai }
	}
}
```

`akit sync run -c akit.conf --once nightly-copy` 从命令行运行一个作业，不提供其他任何服务，也不管它的计划（`--once` 也能把
流作为作业运行），每条记录都写入时以 0 退出，有记录失败（`skip` 或 `dead_letter`，失败数写到 stderr）时以 3 退出，流水线
停止或作业被打断时以 1 退出，用法错误时以 2 退出。之前完成过的作业重新开始；被打断的从其检查点继续。日志写到 stderr，进度
在结束时写到 stdout。

## Admin API、akit sync 与控制台

Admin API 在 `/sync/` 下展示和控制运行中的流水线，路径和请求体与 fit 的相同（[Admin API 指南](admin-api.zh-CN.md#sync)
列出响应的字段）：

| 端点 | 作用 |
| --- | --- |
| `GET /sync/pipelines`、`/sync/pipelines/{name}` | 每条的状态、检查点、队列及其上限、读取、确认和失败的记录数、吞吐、延迟、错误及最后一个错误、各目标的计数、死信 |
| `POST /sync/pipelines/{name}` `{"action": "pause"}` | 挂起源，已读到的照常写入，检查点照常保存 |
| `{"action": "resume"}` | 让它继续；也会从检查点重新启动因错误停止的流水线 |
| `{"action": "snapshot", "confirm": true}` | 从起点重新读取源（删除检查点） |
| `GET`、`PUT {"position", "confirm"}`、`DELETE ?confirm=1` `.../checkpoint` | 查看、设置或重置检查点，流水线从那里重启 |
| `POST .../test` | 测试源和各目标的连接，不写入任何记录：`{"ok", "results"}`，每个结果为 `{"part", "module", "tested", "ok", "error", "warnings", "took_ms"}`，`warnings` 是能通过但会丢数据的情况 |
| `POST .../dry-run` `{"limit", "timeout", "from": "start"}` | 读取最初的记录（5s 内 10 条）经过变换，返回每条变成了什么，不写入任何东西，也不保存位置 |
| `POST /sync/test`、`/sync/dry-run` `{"pipeline": {...}}` | 对尚未应用的流水线配置做同样的事 |
| `GET`、`POST .../dead-letters/replay`、`DELETE` `.../dead-letters` | 列出、重放和删除[死信](#死信) |

会跳过或重放记录的变更（把检查点设到别的位置、有检查点时重置或做快照）在没有 `confirm` 时得到 409。暂停在流水线重启和不改变它
的重载之间保持，akit 重新启动后不保持。同样的操作也可以经 `akit sync` 完成，它像 `akit token` 一样从引导配置（`-c`，未给出时为
`akit.json`）找到 Admin API，并接受 `-timeout`、`-json` 以及 `akit token` 的 TLS 标志：

```sh
akit sync status -c akit.conf
akit sync status -c akit.conf orders-out
akit sync pause -c akit.conf orders-out
akit sync resume -c akit.conf orders-out
akit sync test -c akit.conf orders-out
akit sync dry-run -c akit.conf -limit 5 -wait 10s -from-start orders-out
akit sync checkpoint -c akit.conf orders-out
akit sync checkpoint -c akit.conf -set '{"lsn": "16/B374D848"}' -confirm orders-out
akit sync checkpoint -c akit.conf -reset -confirm orders-out
akit sync snapshot -c akit.conf -confirm orders-out
akit sync dead-letters -c akit.conf -limit 20 orders-out
akit sync dead-letters -c akit.conf -replay -all orders-out
akit sync dead-letters -c akit.conf -drop orders-out 4 7
```

每个命令在 Admin API 拒绝或连接测试失败时以 1 退出，用法错误时以 2 退出。

[控制台](console.zh-CN.md#页面)的**同步**菜单提供同样的功能：**流水线**列出每条的状态、吞吐和延迟迷你图，以及**新建流水线**；
一条流水线的**概览**（暂停、恢复、新快照、测试连接、试运行）、**编辑**（由 schema 生成的表单，其测试和试运行在保存前检查草稿）、
**检查点**和**死信**；以及编辑整个 `sync` 的**同步配置**。每个会跳过、重放或丢失记录的变更都先询问。助手可以读取流水线、
测试它们、试运行它们并列出死信（`sync_pipelines`、`sync_test`、`sync_dry_run`、`sync_dead_letters`），但不修改任何流水线；
只有 `admin.assistant.data.send_records` 允许时，记录的值才会发给模型。

## 指标与日志

Admin API 的 `/metrics` 以 `akit_sync_*`（fit 的 `fit_sync_*`）给出每条流水线的指标，标签为 `pipeline`（及 `sink`）：

| 指标 | 类型 | |
| --- | --- | --- |
| `akit_sync_pipeline_state{state}` | gauge | 所处的状态为 1：`starting`、`running`、`paused`、`retrying`、`finished`、`stopped`、`scheduled`、`killed` |
| `akit_sync_records_read_total`、`akit_sync_read_bytes_total` | counter | 源读到的记录及其大小 |
| `akit_sync_records_acknowledged_total`、`akit_sync_records_failed_total` | counter | 所有目标都拿到的记录，以及失败的记录 |
| `akit_sync_errors_total` | counter | 失败的写入、变换失败、未能写入的死信、源的失败 |
| `akit_sync_queue_records`、`akit_sync_queue_bytes`、`akit_sync_queue_max_records`、`akit_sync_queue_max_bytes` | gauge | 队列及其上限 |
| `akit_sync_lag_seconds` | gauge | 从最后确认的记录的提交时间到其确认的时间 |
| `akit_sync_last_commit_timestamp_seconds` | gauge | 最后确认的记录的提交时间 |
| `akit_sync_source_lag{unit}` | gauge | 落后于源服务器的程度，以其单位计：PostgreSQL 复制槽的 WAL 字节、MySQL 的 binlog 字节、Kafka 的 offset、RabbitMQ 队列中就绪的消息或 JetStream 消费者的待处理消息、Pulsar 订阅的积压、SQL Server 的 CDC 事务或变更跟踪版本 |
| `akit_sync_sink_records_total`、`akit_sync_sink_bytes_total`、`akit_sync_sink_batches_total`、`akit_sync_sink_errors_total`、`akit_sync_sink_retries_total`、`akit_sync_sink_failed_total` | counter | 每个目标：写入的、尝试的批次、失败的、重试的、失败的记录 |
| `akit_sync_dead_letters_total{result}`、`akit_sync_dead_letters_replayed_total`、`akit_sync_dead_letters_dropped_total` | counter | 写入（`result="written"`）或未能写入（`"failed"`）的死信、重放的死信、为腾出空间而删除的死信 |
| `akit_sync_dead_letters_kept`、`akit_sync_dead_letters_kept_bytes` | gauge | 保存的死信 |

吞吐是这些计数器的 `rate()`。`sync` 日志记录器会记下流水线何时启动（从检查点还是从源的起点）、等待其计划、被暂停、恢复、
被杀掉、完成或停止，其错误每 10s 至多记一次，并计数被压下的条数。

## 死信

使用 `on_error dead_letter` 和 `dead_letters` 目标时，每条仍然失败的记录连同其错误、失败位置（目标或变换）和尝试次数保存在
`<state_dir>/<pipeline>.dead_letters.jsonl`（或 `path`）中，同步到磁盘后才算写入；这个文件与 fit 的逐行相同。它有上限：
`max_records`（10,000）和 `max_bytes`（64 MiB）；满了时死信被拒绝，流水线停止，什么都不丢，除非设置 `when_full drop_oldest`。

```fit
sync {
	state_dir /var/lib/akit/sync
	pipelines orders {
		source generate { records 100 }
		sinks out { sink stdout }
		on_error dead_letter
		dead_letter { name errors; sink dead_letters { max_records 50000; when_full refuse } }
	}
}
```

原因修好之后（映射、列、约束），`akit sync dead-letters -replay -all orders`（或控制台的**死信**）停止流水线，把每封死信
写到它失败的那个目标（变换导致失败的，再经过变换写到每个目标），删除写入成功的，保留并报告再次失败的，然后重新启动流水线。
重放按记录原样写入，会覆盖目标中该键之后的任何变更。`-drop` 删除死信。

## 运维

**新快照。** 数据库源用新的快照重新读取它的表：`akit sync snapshot -confirm`，或控制台的**新快照**，删除检查点并重启流水线，
于是源按其参数开始（先快照，再变更）；作业则立即重新开始。在流无法续读时需要这样做：binlog 已清理或 oplog 已滚过检查点、
PostgreSQL 复制槽被删除、MongoDB 的流失效。幂等的目标把这些行再写一遍，覆盖已有的；流水线无法跟随期间在源端删除的行会留在
目标中。

**重置与位置。** `akit sync checkpoint -reset -confirm` 删除检查点（有计划的作业随后等待下一次时间）；
`-set '{"lsn": "16/B374D848"}' -confirm` 设置一个，格式与 `akit sync checkpoint` 显示的相同。两者都会停止流水线、写入、再重启
它。设在记录之后的位置会跳过它们；设在之前的会重放它们。

**迁移流水线**到另一个 akit，或在 fit 与 akit 之间迁移：在原处停止它（从配置中移除，或停止服务器），把
`<state_dir>/<name>.json`（及其死信）复制到新服务器的 `state_dir`，再在那里加上它。使用 `checkpoint sink` 时，注意表名
（`checkpoint_table`）。PostgreSQL 复制槽或 MySQL 的 `server_id` 属于这条流水线：永远不要在两个服务器上运行同一条流水线。

**移除流水线**会留下它的检查点文件，之后加入的同名流水线会从它开始；要从头开始就删除这个文件。删除它创建的 PostgreSQL 复制槽，
因为没人读的复制槽会无休止地保留 WAL。

**故障。** 停机的目标会让它的流水线等待：队列填满，源等待，延迟增长（`akit_sync_lag_seconds`、`akit_sync_source_lag`），
目标恢复应答后流水线从原处继续。因 `on_error stop` 停止的流水线等待 `akit sync resume`（修好之后）、配置变更或重启；状态和
日志会说明是哪条记录、为什么。失败的源只要还在失败就会从检查点重启，每次失败都会计数并记日志。崩溃或 `kill -9` 不会丢任何
东西；检查点之后的记录会再写一遍。

**上限。** 流水线持有的一切都有上限：队列（记录数和字节数）、每一批、一行或一个事件（`max_line_bytes`）、HTTP 源的待处理
请求及其字节、插件的内存和时间、保存的死信。期间源服务器保留什么不归 akit 限制：流水线停止期间，PostgreSQL 复制槽保留 WAL，
MySQL 保留 binlog，所以请关注 `akit_sync_source_lag` 和 `lag_warning` 日志，并删除不再读取的东西。批次大的目标（S3、
ClickHouse）请调大 `queue`，服务器能更快承受的作业请调大 `job.max_parallel`。

**安全。** 密码和令牌来自环境变量，从不出现在配置及其历史中；TLS 会校验；HTTP 源经由路由访问，所以请在 `sync_ingest` 之前
放上认证和限流。流水线登录所用的用户只需要上面表中列出的权限。

## 示例

四份完整的配置，服务器和变量就绪后即可运行（`akit run -c` 该文件，或用 `akit sync run` 运行其中一条流水线）。每份都在回环
地址上提供 Admin API，供 `akit sync status` 和控制台的同步页面使用。

### 文件到 Elasticsearch

日志文件写入 Elasticsearch，就像 Filebeat 那样：跟踪 `/var/log/app` 中的 JSON 行，跨越轮转，写入按天的索引，调试日志先被
丢弃。检查点（每个文件的标识和偏移）只在 Elasticsearch 拿到这些行之后才保存，所以重启、崩溃或 `kill -9` 都不会丢失。行没有
键，所以由 Elasticsearch 生成 `_id`，崩溃后重放的行会被索引两次；用每行唯一的字段作键（`transforms key { fields request_id }`），
重放就会合并。Elasticsearch 拒绝的行（如映射错误）作为死信保存。

```fit
sync {
	state_dir /var/lib/akit/sync

	pipelines app-logs {
		source file {
			paths /var/log/app/*.log
			codec json
			multiline { start "^\\{" }
		}
		transforms filter {
			action drop
			where { field level; equals debug }
		}
		sinks search {
			sink elasticsearch {
				urls https://es1:9200 https://es2:9200
				username akit
				password_env ES_PASSWORD
				index app-logs-{yyyy.MM.dd}
			}
			batch { max_records 1000; max_bytes 5242880; max_wait 1s }
		}
		on_error dead_letter
		dead_letter { name refused; sink dead_letters }
		queue { max_records 20000; max_bytes 67108864 }
	}
}

admin { address 127.0.0.1:2019 }
```

### MySQL 到 PostgreSQL，恰好一次

在 PostgreSQL 中保持 MySQL 的表：先无锁地读 `shop` 各表的快照，再以副本身份读 binlog，每个 MySQL 事务连同流水线的位置
（`checkpoint sink`）写成一个 PostgreSQL 事务，所以两者之间的崩溃不会让任何一行写两次。MySQL 需要按[上文](#各个源对服务器的要求)
开启 binlog；PostgreSQL 中需在模式 `shop` 下建好这些表，主键与 MySQL 表相同。MySQL 的 DDL 只报告，不执行：请自行修改
PostgreSQL 中的表。

```fit
sync {
	state_dir /var/lib/akit/sync

	pipelines shop-replica {
		source mysql {
			address mysql.internal:3306
			username akit_repl
			password_env MYSQL_PASSWORD
			tls true
			server_id 4101
			tables shop.*
			exclude shop.tmp_*
			snapshot initial
		}
		sinks replica {
			sink postgres {
				address pg.internal:5432
				user akit
				password_env PG_PASSWORD
				database replica
				table "{namespace}"
				checkpoint sink
				transactions source
			}
			batch { max_records 1000; max_wait 200ms }
		}
	}
}

admin { address 127.0.0.1:2019 }
```

### PostgreSQL 到 Kafka

PostgreSQL 的变更写入 Kafka，就像 Debezium 那样：先读表的快照，再经逻辑复制读每个 insert、update 和 delete，每张表写到
自己的主题，采用 Debezium 格式，以主键为消息键，所以同一行的变更保持顺序。只有当 Kafka 拿到某个 LSN 之前的变更后，才把该
LSN 告诉复制槽，所以重启、崩溃或 `kill -9` 都不会丢失。服务器需要 `wal_level = logical`，用户需有 `REPLICATION` 属性和表的
`SELECT` 权限；流水线永久移除时请删除复制槽。

```fit
sync {
	state_dir /var/lib/akit/sync

	pipelines shop-cdc {
		source postgres {
			address db.internal:5432
			user repl
			password_env PG_PASSWORD
			database shop
			sslmode verify-full
			create true
			publication akit_shop
			slot akit_shop
			tables public.orders public.order_items
			snapshot initial
			lag_warning 1073741824
		}
		sinks kafka {
			sink kafka {
				brokers kafka-1:9093 kafka-2:9093
				tls true
				sasl SCRAM-SHA-512
				username akit
				password_env KAFKA_PASSWORD
				topic cdc.{namespace}
				codec debezium
				compression zstd
				create_topics { partitions 6; replication_factor 3 }
			}
			batch { max_records 2000; max_wait 200ms }
		}
	}
}

admin { address 127.0.0.1:2019 }
```

### WASM 变换

经过你自己编写的 WebAssembly 变换的流水线：`users.ndjson` 按行读入，插件（即[上文的那个](#插件)，按 akit 的名字构建）丢弃
测试账号，其余记录写到标准输出。除 akit 外不需要别的：`akit sync run -c users.conf --once users`。插件处理失败的记录进入
`state_dir` 中的死信。

```fit
sync {
	state_dir /var/lib/akit/sync

	pipelines users {
		source file {
			paths data/users.ndjson
			codec json
		}
		transforms key { fields id }
		transforms wasm {
			path plugins/sync.wasm
			config "{\"drop_domain\": \"example.test\"}"
			instances 2
			timeout 500ms
		}
		sinks out { sink stdout }
		on_error dead_letter
		dead_letter { name errors; sink dead_letters }
	}
}
```

## 互操作

每个连接器 crate 都有针对真实服务器的互操作测试，在没有设置指明服务器的变量时为 `#[ignore]` 或被跳过，对 Docker 中的
服务器运行；启动这些服务器的脚本会打印这些变量（`tests/sync/*.sh`，以及一些 crate 旁的 `tests/*.sh`）。大多数测试经在随机
时刻被杀掉的流水线复制数据，最后把目标与源对照；`tests/sync/exactly_once.rs` 统计写入的每一行，以检查 `checkpoint sink`。

`tests/sync/run.sh` 按家族运行它们，与 fit 的 `test/sync/run.sh` 相同：启动每个家族的服务器，要求其测试运行
（`AKIT_SYNC_INTEROP=required`），再删除其服务器。`SYNC_FAMILIES` 选择家族（`search`、`mysql`、`postgres`、`mongo`、
`kafka`、`tidb`、`mq`、`mssql`、`olap`、`obs`，以及点名时的 `matrix`）；脚本的头部说明每个家族启动和运行什么。它在基准测试
主机上运行，也在 CI 的 `Sync interop` 工作流中运行（`.github/workflows/sync-interop.yml`，每个家族一个作业，每周、发布标签
时和手动触发）：

```sh
tests/sync/run.sh                          # 除矩阵外的每个家族
SYNC_FAMILIES="mq obs" tests/sync/run.sh   # 这两个
```

服务器：

| Crate | 服务器 |
| --- | --- |
| `akit-sync-elasticsearch` | Elasticsearch 8.19、OpenSearch 2.19（`tests/sync/search.sh`） |
| `akit-sync-clickhouse` | ClickHouse 25.8（`tests/sync/search.sh`） |
| `akit-sync-doris` | Doris 2.1、StarRocks 3.4（`tests/sync/olap.sh`） |
| `akit-sync-loki`、`akit-sync-otlp` | Loki 3.5、OpenTelemetry Collector（`tests/sync/obs.sh`） |
| `akit-sync-mysql`、`akit-sync-tidb` | MySQL 5.7、8.0 和 8.4，MariaDB 10.11 和 11，TiDB 8.5；基于 Kafka 的 PD、TiKV、TiDB 和 TiCDC（`tests/sync/mysql.sh`、`tidb.sh`） |
| `akit-sync-postgres` | PostgreSQL 13 到 17（`tests/sync/postgres.sh`） |
| `akit-sync-mssql` | SQL Server 2019 和 2022，`encrypt strict` 用 2025；MIT KDC（`tests/mssql.sh`） |
| `akit-sync-mongo` | MongoDB 6、7 和 8 的副本集（`tests/mongo.sh`） |
| `akit-sync-kafka` | Kafka 3.9（三个 KRaft broker）、Redpanda 25.2（`tests/kafka.sh`） |
| `akit-sync-mqtt` | Mosquitto 2、EMQX 5（`tests/mqtt.sh`） |
| `akit-sync-rabbitmq` | RabbitMQ 3.13 和 4.1（`tests/rabbitmq.sh`） |
| `akit-sync-nats` | nats-server 2.10 和 2.11，各三个 JetStream 节点（`tests/sync/nats.sh`） |
| `akit-sync-pulsar` | Pulsar 3.0 和 4.0（`tests/pulsar.sh`） |
| `akit-sync-redis` | Redis 7.4、Valkey 8.1（`tests/sync/search.sh`） |
| `akit-sync-s3` | MinIO、SeaweedFS（`tests/sync/search.sh`） |
| `akit-sync-influxdb`、`akit-sync-tdengine` | InfluxDB 2.7 和 3 Core、TDengine 3.3（`tests/sync/obs.sh`） |
| `akit-sync-qdrant`、`akit-sync-milvus` | Qdrant 1.15、Milvus 2.5（`tests/sync/obs.sh`） |

fit 的互操作和恢复矩阵即 `tests/sync-matrix`（`tests/sync/matrix.sh`，家族 `matrix`）：每个源（PostgreSQL、MySQL、
MongoDB、经 TiCDC 的 TiDB、Kafka、RabbitMQ、NATS、Pulsar、Mosquitto 和 EMQX 上的 MQTT、SQL Server、Doris）同时写入
PostgreSQL、MySQL、MongoDB、Elasticsearch、ClickHouse 和 Redis，在混合负载下于崩溃点杀掉流水线，之后每个目标都逐行等于源；
矩阵见其 [README](../../tests/sync-matrix/README.zh-CN.md)。它的 `obs` 测试让 PostgreSQL 源经 `embed` 写入 Qdrant 和
Milvus，以及 MQTT 写入 InfluxDB，经历杀进程（家族 `obs`）。

## akit 与 fit 的不同之处

- **名字。** `akit sync` 对应 `fit sync`，控制台对应 fit 的工作台，指标为 `akit_sync_*`，`checkpoint sink` 的表为
  `_akit_sync_checkpoints`，WASM ABI 的名字为 `akit_sync_*`，Loki 的默认标签为 `job: akit`，OTLP 的默认属性为
  `akit.namespace` 和 `akit.op`、作用域为 `akit`，Kafka 和 MongoDB 客户端名为 `akit-sync`。保持 fit 的，以便 fit 与 akit
  能读对方的数据：检查点和死信文件、记录 ID、`fit-id`、RabbitMQ 的 `fit-*` 和 NATS 的 `Fit-*` 头、ClickHouse 的 `fit-`
  去重令牌、Doris 的 label、`service_name` 的默认值 `fit`。
- **线程而不是 goroutine。** 流水线的各部分是操作系统线程，每条流水线几个，Pulsar 每个连接一个读线程；同步的任何部分都不在
  akio 的 I/O 线程上运行。
- **插件**在 akio-wasm 上运行，而不是 wazero，按 fit 的 ABI 名字构建的插件不会被读取：请按 akit 的名字重新构建。
- **更多的并行写入器。** `mssql` 目标经 `job.max_parallel` 个写入器写入作业，fit 的只有一个。
- **流水线可能遇到的小差别**：`file` 连接器只支持 Unix；ClickHouse 只有 `password_env` 而没有 `username` 会被拒绝；gzip 压缩的
  S3 对象与 fit 的字节不同（行相同）；MySQL 中不是 UTF-8 的文本以 bytes 到达目标；Doris 的加载在前端重定向之后只发送一次请求体。
- **互操作**：按 crate 测试，也在矩阵中测试，与 fit 相同，由 `tests/sync/run.sh` 运行（[见上](#互操作)）。
