# Sync's interoperability and recovery matrix

[English](README.md) | [简体中文](README.zh-CN.md)

I199, fit's I192 and I222 (`test/sync`'s matrix): every source akit has, against one fixed set of
sinks, through crashes. For each source, a pipeline of the source into all six sinks at once is
started; a mixed load is written to the source (inserts, updates, deletes, key changes where the
source has them, transactions of one change and of two to four, text with quotes, a backslash and
non-ASCII, a nullable column) while the pipeline is killed again and again at akit-sync's crash
points (`Point::ALL`, the first kill before its first checkpoint); at the end every sink must hold
what the source holds, row for row (fit's `mxModel`, `mxDiff`). Each kill round is given a share of
the load held back until it starts, and kills at its point's next time once it has used it, so that
a source whose load ends early (SQL Server's) is still killed in every round; a run with no kill
fails.

## Running it

On the benchmark host (Linux, Docker), not on macOS (rules 23 and 25):

```sh
sh tests/sync/matrix.sh                                              # epoll
AKIO_TEST_BACKEND=uring AKIO_DEFAULT_BACKEND=uring sh tests/sync/matrix.sh   # io_uring
```

`tests/sync/matrix.sh` starts one server of each kind through each family's own script
(containers `akit-mx-*`, host ports from `MX_PORT`, 29500), runs
`cargo test -p akit-sync-matrix --test matrix` with `AKIT_SYNC_INTEROP=required` through
`tools/test-timeout.sh`, and removes everything (`KEEP=1` keeps the servers).
`AKIT_SYNC_MATRIX_SOURCES=postgres,kafka` picks sources' families, `AKIT_SYNC_MATRIX=full` runs
the larger load (1,000 rows, 2,500 transactions, 10 kills; 200, 500 and 4 by default). Each source
prints its seed, so that a failure can be told apart.

The crate's `obs` target (I213) holds fit's `TestEmbedPostgresAcrossKills` (the PostgreSQL source
through `embed` into Qdrant and Milvus) and `TestInfluxDBFromMQTT` (MQTT into InfluxDB), both
across kills; `tests/sync/run.sh`'s `obs` family runs it.

Without the servers, `cargo test -p akit-sync-matrix` checks every source's and sink's config
against akit's registry (`matrix_configs_check`) and the load model, and skips the matrix.

## The matrix

✓: every sink equal to the source after the load and the kills, on epoll and io_uring
(2026-12-01, the default size).

| Source | PostgreSQL 17 | MySQL 8.4 | MongoDB 8 | Elasticsearch 8.19 | ClickHouse 25.8 | Redis 7.4 (keys) |
| --- | --- | --- | --- | --- | --- | --- |
| PostgreSQL 17 (logical replication) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| MySQL 8.4 (binlog) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| MongoDB 8 (change streams) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| TiDB through TiCDC (canal-json in Kafka) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| Kafka (Debezium's events, three brokers) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| RabbitMQ 4.1 (a quorum queue) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| NATS 2.11 (JetStream) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| SQL Server 2022 (CDC) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| Doris 2.1 (a cursor's polls) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| Pulsar 4.0 (a topic, message IDs) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| MQTT: Mosquitto 2 (QoS 1, a kept session) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| MQTT: EMQX 5.8 (QoS 1, a kept session) | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |

As in fit's matrix, MongoDB's load has no key changes (`_id` is immutable) and, like Kafka's, the
queues' (RabbitMQ, NATS, Pulsar, MQTT) and Doris', no transactions of several changes (each change
is its own event); the others have both.
