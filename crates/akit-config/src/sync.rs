//! fit's `sync` (I170, fit's `config/sync.go`, its decision 036): the sync role's pipelines, each
//! a source, its transforms and its sinks, with one checkpoint, read with fit's fields, defaults,
//! bounds and checks.
//!
//! Connectors and transforms are modules of the namespaces `sync.sources`, `sync.sinks` and
//! `sync.transforms`. The ones akit has (the source `generate`, the sinks `memory` and `stdout`,
//! the built-in transforms of [`Transform`], I171, the `wasm` transform, source and sink, I172,
//! the `file` source and sink with their `codec`, I173, the `elasticsearch` sink, I175, and
//! source, I176, the `mongo` source and sink, I189-I190b, and the `postgres` source, I185) have their params read here,
//! as strictly as a handler's; fit's other connectors, transforms and codecs are refused as
//! not supported yet; any other
//! name is kept with its params for the sync runtime's registry to find (`akit-sync`), which
//! reports one it has not.
//!
//! What is left out is kept empty or zero; the methods give fit's defaults for it. A pipeline of
//! mode `once` is a job (I174, fit's I167): its `job` says how many chunks are read at once and
//! when it starts again ([`cron`]).

use std::time::Duration;

use crate::decode::{Decoder, Obj};
use crate::error::join_field;
use crate::json::{Kind, Node};
use crate::roles::{bytes, count, duration, text_at};
use crate::value::Value;

mod clickhouse;
mod codec;
pub mod cron;
mod doris;
mod elasticsearch;
mod embed;
mod file;
mod http;
mod influxdb;
mod kafka;
mod loki;
mod milvus;
mod mongo;
mod mqtt;
mod mssql;
mod mysql;
mod nats;
mod otlp;
mod postgres;
mod pulsar;
mod qdrant;
mod rabbitmq;
mod redis;
mod s3;
mod tdengine;
mod tidb;
mod transform;
mod wasm;

pub use clickhouse::{
    ChDeletes, ChSnapshot, ChTablePart, ClickHouseConn, ClickHouseSink, ClickHouseSource,
    DEFAULT_CH_DELETED_COLUMN, DEFAULT_CH_MAX_REQUEST_BYTES, DEFAULT_CH_PAGE_ROWS,
    DEFAULT_CH_POLL_INTERVAL, DEFAULT_CH_TIMEOUT, DEFAULT_CH_VERSION_COLUMN, MAX_CH_PAGE_ROWS,
    parse_ch_table,
};
pub use codec::{Codec, CsvCodec, JsonCodec, JsonForm, LineCodec, RawCodec, ZoneCodec};
pub use doris::{
    DEFAULT_DORIS_ADDRESS, DEFAULT_DORIS_LABEL_PREFIX, DEFAULT_DORIS_MAX_REQUEST_BYTES,
    DEFAULT_DORIS_PAGE_ROWS, DEFAULT_DORIS_POLL_INTERVAL, DEFAULT_DORIS_TIMEOUT, DorisDeletes,
    DorisFlavor, DorisFormat, DorisSink, DorisSnapshot, DorisSource, MAX_DORIS_PAGE_ROWS,
    doris_reserved_property, parse_doris_table, valid_label_prefix,
};
pub use elasticsearch::{
    DEFAULT_ES_CHUNK_DOCUMENTS, DEFAULT_ES_DELAY, DEFAULT_ES_KEEP_ALIVE, DEFAULT_ES_MAX_PAGE_BYTES,
    DEFAULT_ES_MAX_REQUEST_BYTES, DEFAULT_ES_PAGE_SIZE, DEFAULT_ES_POLL_INTERVAL,
    DEFAULT_ES_TIMEOUT, ElasticsearchSink, ElasticsearchSource, EsAction, EsDate, EsIndexPart,
    EsSnapshot, MAX_ES_PAGE_SIZE, MAX_ES_SLICES, parse_es_index,
};
pub(crate) use embed::link as link_embed;
pub use embed::{
    DEFAULT_EMBED_ATTEMPTS, DEFAULT_EMBED_BATCH_RECORDS, DEFAULT_EMBED_CACHE_BYTES,
    DEFAULT_EMBED_INTO, DEFAULT_EMBED_MAX_PARALLEL, DEFAULT_EMBED_MAX_TEXT_BYTES,
    DEFAULT_EMBED_TIMEOUT, Embed, EmbedProxy, MAX_EMBED_ATTEMPTS, MAX_EMBED_BATCH_RECORDS,
    MAX_EMBED_DIMENSIONS, MAX_EMBED_MAX_PARALLEL,
};
pub use file::{
    DEFAULT_FILE_CLOSE_AFTER, DEFAULT_FILE_FINGERPRINT_BYTES, DEFAULT_FILE_MAX_FILES,
    DEFAULT_FILE_MAX_LINE_BYTES, DEFAULT_FILE_MAX_OPEN_FILES, DEFAULT_FILE_MULTILINE_LINES,
    DEFAULT_FILE_POLL_INTERVAL, DEFAULT_FILE_SCAN_INTERVAL, FilePart, FileSink, FileSource,
    MAX_FILE_FILES, MAX_FILE_FINGERPRINT_BYTES, MAX_FILE_LINE_BYTES, MAX_FILE_MULTILINE_LINES,
    MAX_FILE_OPEN_FILES, Multiline, parse_file_template,
};
pub(crate) use http::sync_ingest;
pub use http::{
    DEFAULT_HTTP_IDEMPOTENCY_HEADER, DEFAULT_HTTP_MAX_PENDING_BYTES,
    DEFAULT_HTTP_MAX_PENDING_REQUESTS, DEFAULT_HTTP_MAX_REQUEST_BYTES, DEFAULT_HTTP_NAMESPACE,
    DEFAULT_HTTP_SINK_TIMEOUT, DEFAULT_INGEST_MAX_BODY_BYTES, DEFAULT_INGEST_RETRY_AFTER,
    DEFAULT_INGEST_TIMEOUT, HttpForm, HttpFormat, HttpFraming, HttpMethod, HttpSink, HttpSource,
    MAX_HTTP_PENDING_REQUESTS, MAX_INGEST_BODY_BYTES, SyncIngest, valid_token,
};
pub use influxdb::{
    DEFAULT_INFLUX_MAX_REQUEST_BYTES, DEFAULT_INFLUX_TIMEOUT, InfluxApi, InfluxSink, TsdbDeletes,
    TsdbPart, TsdbPrecision, parse_tsdb_template,
};
pub use kafka::{
    DEFAULT_KAFKA_MAX_BATCH_BYTES, DEFAULT_KAFKA_MAX_WAIT, DEFAULT_KAFKA_PARTITION_MAX_BYTES,
    DEFAULT_KAFKA_TIMEOUT, KAFKA_CLIENT_ID, KafkaConn, KafkaSink, KafkaSource, KafkaTopicCreate,
    valid_kafka_topic,
};
pub use loki::{
    DEFAULT_LOG_SINK_TIMEOUT, DEFAULT_LOKI_LABELS, DEFAULT_LOKI_MAX_REQUEST_BYTES, LogConn,
    LokiEncoding, LokiSink, RecordPart, parse_record_template,
};
pub use milvus::{DEFAULT_MILVUS_PRIMARY_KEY, MilvusSink};
pub use mongo::{
    DEFAULT_MONGO_BATCH_SIZE, DEFAULT_MONGO_CHUNK_DOCUMENTS, DEFAULT_MONGO_CONNECT_TIMEOUT,
    DEFAULT_MONGO_MAX_AWAIT, DEFAULT_MONGO_MAX_CONNS, DEFAULT_MONGO_REQUEST_BYTES,
    DEFAULT_MONGO_TIMEOUT, MAX_MONGO_BATCH_SIZE, MAX_MONGO_CONNS, MAX_MONGO_REQUEST_BYTES,
    MongoConn, MongoSink, MongoSource,
};
pub use mqtt::{
    DEFAULT_MQTT_IDLE, DEFAULT_MQTT_KEEP_ALIVE, DEFAULT_MQTT_MAX_INFLIGHT,
    DEFAULT_MQTT_MAX_PACKET_SIZE, DEFAULT_MQTT_RECEIVE_MAXIMUM, DEFAULT_MQTT_SESSION_EXPIRY,
    DEFAULT_MQTT_TIMEOUT, DEFAULT_MQTT_TOPIC, MQTT_AUTH_METHODS, MQTT_MAX_VARINT, MqttConn,
    MqttSink, MqttSource, MqttWill, mqtt_topic_filter_error, mqtt_topic_name_error,
    valid_mqtt_string,
};
pub use mssql::{
    DEFAULT_MSSQL_ADDRESS, DEFAULT_MSSQL_AUTHORITY, DEFAULT_MSSQL_BATCH_SIZE,
    DEFAULT_MSSQL_BULK_ROWS, DEFAULT_MSSQL_CHECKPOINT_TABLE, DEFAULT_MSSQL_KRB5_CONF,
    DEFAULT_MSSQL_POLL_INTERVAL, DEFAULT_MSSQL_TABLE, DEFAULT_MSSQL_TIMEOUT,
    DEFAULT_MSSQL_WINDOW_ROWS, DEFAULT_MSSQL_WINDOW_TRANSACTIONS, MAX_MSSQL_BATCH_SIZE,
    MAX_MSSQL_WINDOW_ROWS, MAX_MSSQL_WINDOW_TRANSACTIONS, MssqlAuth, MssqlConn, MssqlEncrypt,
    MssqlSink, MssqlSource,
};
pub use mysql::{
    DEFAULT_MYSQL_ADDRESS, DEFAULT_MYSQL_BATCH_SIZE, DEFAULT_MYSQL_CHECKPOINT_TABLE,
    DEFAULT_MYSQL_CHUNK_ROWS, DEFAULT_MYSQL_HEARTBEAT, DEFAULT_MYSQL_TABLE, DEFAULT_MYSQL_TIMEOUT,
    DEFAULT_MYSQL_TRANSACTION_BYTES, DEFAULT_TIDB_TRANSACTION_BYTES, MAX_MYSQL_BATCH_SIZE,
    MysqlConn, MysqlSink, MysqlSource,
};
pub use nats::{
    DEFAULT_NATS_ACK_WAIT, DEFAULT_NATS_BATCH, DEFAULT_NATS_BUFFER, DEFAULT_NATS_MAX_ACK_PENDING,
    DEFAULT_NATS_MAX_IN_FLIGHT, DEFAULT_NATS_MAX_WAIT, DEFAULT_NATS_TIMEOUT, NATS_CONNECTION_NAME,
    NatsConn, NatsSink, NatsSource, nats_filter, nats_name, nats_subject,
};
pub use otlp::{
    DEFAULT_OTLP_ATTRIBUTES, DEFAULT_OTLP_MAX_REQUEST_BYTES, DEFAULT_OTLP_SERVICE_NAME,
    OTLP_LOGS_PATH, OtlpBody, OtlpEncoding, OtlpLogsSink,
};
pub use postgres::{
    DEFAULT_POSTGRES_ADDRESS, DEFAULT_POSTGRES_CHUNK_ROWS, DEFAULT_POSTGRES_CONNECT_TIMEOUT,
    DEFAULT_POSTGRES_LAG_WARNING, DEFAULT_POSTGRES_SNAPSHOT_PARALLEL,
    DEFAULT_POSTGRES_STATUS_INTERVAL, MAX_POSTGRES_SNAPSHOT_PARALLEL, PostgresConn, PostgresSource,
    split_table,
};
pub use postgres::{
    DEFAULT_POSTGRES_CHECKPOINT_TABLE, DEFAULT_POSTGRES_COPY_MIN_ROWS,
    DEFAULT_POSTGRES_MAX_STATEMENT_ROWS, DEFAULT_POSTGRES_SINK_TIMEOUT, DEFAULT_POSTGRES_TABLE,
    MAX_POSTGRES_STATEMENT_ROWS, PostgresSink,
};
pub use pulsar::{
    DEFAULT_PULSAR_MAX_BATCH_BYTES, DEFAULT_PULSAR_MAX_BATCH_MESSAGES,
    DEFAULT_PULSAR_PRODUCER_NAME, DEFAULT_PULSAR_RECEIVER_QUEUE, DEFAULT_PULSAR_TIMEOUT,
    MAX_PULSAR_RECEIVER_QUEUE, PulsarConn, PulsarSink, PulsarSource, pulsar_full_topic,
    valid_pulsar_name,
};
pub use qdrant::{
    CollectionPart, DEFAULT_QDRANT_VECTOR_FIELD, DEFAULT_VECTOR_MAX_REQUEST_BYTES,
    DEFAULT_VECTOR_SINK_TIMEOUT, QdrantSink, VectorConn, parse_collection_template,
    static_collection,
};
pub use rabbitmq::{
    DEFAULT_RABBITMQ_FRAME_MAX, DEFAULT_RABBITMQ_HEARTBEAT, DEFAULT_RABBITMQ_IDLE_END,
    DEFAULT_RABBITMQ_MAX_MESSAGE_BYTES, DEFAULT_RABBITMQ_PREFETCH, DEFAULT_RABBITMQ_TIMEOUT,
    RABBITMQ_CONNECTION_NAME, RabbitConn, RabbitSink, RabbitSource, RabbitStreamStart,
};
pub use redis::{
    DEFAULT_REDIS_ADDRESS, DEFAULT_REDIS_BLOCK, DEFAULT_REDIS_COUNT, DEFAULT_REDIS_MAX_PIPELINE,
    DEFAULT_REDIS_TIMEOUT, MAX_REDIS_COUNT, MAX_REDIS_PIPELINE, REDIS_CLIENT_NAME, RedisConn,
    RedisForm, RedisPart, RedisSink, RedisSource, RedisValue, parse_redis_template,
};
pub use s3::{
    DEFAULT_S3_KEY, DEFAULT_S3_MAX_LINE_BYTES, DEFAULT_S3_MAX_OBJECT_BYTES,
    DEFAULT_S3_POLL_INTERVAL, DEFAULT_S3_RANGE_BYTES, DEFAULT_S3_REGION, DEFAULT_S3_TIMEOUT,
    MAX_S3_OBJECT_BYTES, MAX_S3_RANGE_BYTES, S3Conn, S3Decompress, S3KeyPart, S3KeyPh, S3Sink,
    S3Source, parse_s3_endpoint, parse_s3_key,
};
pub use tdengine::{
    DEFAULT_TD_MAX_REQUEST_BYTES, DEFAULT_TD_TIME_COLUMN, DEFAULT_TD_TIMEOUT, TdMode, TdengineSink,
    check_td_ident,
};
pub use tidb::{
    DEFAULT_TIDB_ADDRESS, DEFAULT_TIDB_PAGE_ROWS, DEFAULT_TIDB_USERNAME, MAX_TIDB_PAGE_ROWS,
    TidbSource,
};
pub use transform::{
    CAST_TYPES, Cast, Condition, Deletes, Envelope, Fields, Filter, Key, KeyFormat, META_NAMES,
    Mask, MaskWith, Nest, OP_NAMES, Route, RouteRule, Shape, Test, TplPart, Transform,
    parse_template,
};
pub use wasm::{
    DEFAULT_WASM_BATCH_RECORDS, DEFAULT_WASM_CONNECTOR_TIMEOUT, DEFAULT_WASM_MAX_OUTPUT_BYTES,
    DEFAULT_WASM_MAX_RESPONSE_BYTES, DEFAULT_WASM_POLL_INTERVAL, DEFAULT_WASM_SYNC_INSTANCES,
    DEFAULT_WASM_SYNC_TIMEOUT, MAX_WASM_BATCH_RECORDS, MAX_WASM_SYNC_BYTES,
    MAX_WASM_SYNC_INSTANCES, WasmCodec, WasmSink, WasmSource, WasmTransform,
};

/// fit's `DefaultSyncQueueRecords`.
pub const DEFAULT_QUEUE_RECORDS: usize = 10_000;
/// fit's `DefaultSyncQueueBytes`.
pub const DEFAULT_QUEUE_BYTES: u64 = 64 << 20;
/// fit's `DefaultSyncBatchRecords`.
pub const DEFAULT_BATCH_RECORDS: usize = 500;
/// fit's `DefaultSyncBatchBytes`.
pub const DEFAULT_BATCH_BYTES: u64 = 4 << 20;
/// fit's `DefaultSyncMaxAttempts`.
pub const DEFAULT_MAX_ATTEMPTS: usize = 5;
/// The most `retry.max_attempts` may be.
pub const MAX_ATTEMPTS: usize = 1000;
/// fit's `DefaultSyncCheckpoint`.
pub const DEFAULT_CHECKPOINT: Duration = Duration::from_secs(5);
/// fit's `DefaultSyncBatchWait`.
pub const DEFAULT_BATCH_WAIT: Duration = Duration::from_secs(1);
/// fit's `DefaultSyncBackoff`.
pub const DEFAULT_BACKOFF: Duration = Duration::from_millis(200);
/// fit's `DefaultSyncMaxBackoff`.
pub const DEFAULT_MAX_BACKOFF: Duration = Duration::from_secs(30);
/// fit's `MaxGenerateTx`: the most records a `generate` transaction may hold.
pub const MAX_GENERATE_TX: usize = 100_000;
/// fit's `DefaultSyncMaxParallel`: `job.max_parallel` when left out.
pub const DEFAULT_MAX_PARALLEL: usize = 4;
/// fit's `MaxSyncParallel`: the most `job.max_parallel` may be.
pub const MAX_PARALLEL: usize = 256;
/// fit's `DefaultMemoryRecords`: the most records a `memory` store keeps by default.
pub const DEFAULT_MEMORY_RECORDS: usize = 100_000;

/// `sync`: fit's sync role, as fit's `config.Sync`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sync {
    /// `state_dir`: the directory each pipeline's checkpoint is kept in,
    /// `<state_dir>/<pipeline>.json`. Required.
    pub state_dir: String,
    /// `pipelines`.
    pub pipelines: Vec<Pipeline>,
}

/// A pipeline's `mode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// `stream`, the default: follows the source for good.
    #[default]
    Stream,
    /// `once`: stops at the source's end, its checkpoint written.
    Once,
}

/// A pipeline's `on_error`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OnError {
    /// `stop`, the default: the pipeline stops, its checkpoint before the record.
    #[default]
    Stop,
    /// `skip`: the record is left out of that sink, and logged.
    Skip,
    /// `dead_letter`: the record goes to the `dead_letter` sink.
    DeadLetter,
}

/// One of `sync.pipelines`, as fit's `config.SyncPipeline`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Pipeline {
    /// `name`: unique, naming its checkpoint file.
    pub name: String,
    /// `source`.
    pub source: Source,
    /// `transforms`, in order: modules of `sync.transforms`.
    pub transforms: Vec<Transform>,
    /// `sinks`: at least one.
    pub sinks: Vec<Sink>,
    /// `mode`.
    pub mode: Mode,
    /// `on_error`.
    pub on_error: OnError,
    /// `dead_letter`: with `on_error` `dead_letter`, and only with it.
    pub dead_letter: Option<Sink>,
    /// `checkpoint_interval`: [`DEFAULT_CHECKPOINT`] when zero.
    pub checkpoint_interval: Duration,
    /// `queue.max_records`: [`DEFAULT_QUEUE_RECORDS`] when 0.
    pub queue_records: usize,
    /// `queue.max_bytes`: [`DEFAULT_QUEUE_BYTES`] when 0.
    pub queue_bytes: u64,
    /// `retry.max_attempts`: [`DEFAULT_MAX_ATTEMPTS`] when 0.
    pub max_attempts: usize,
    /// `retry.backoff`: [`DEFAULT_BACKOFF`] when zero.
    pub backoff: Duration,
    /// `retry.max_backoff`: [`DEFAULT_MAX_BACKOFF`] when zero.
    pub max_backoff: Duration,
    /// `job`: only with mode `once` (I174, fit's I167).
    pub job: Option<Job>,
}

/// A pipeline's `job`, as fit's `config.SyncJob`: how a pipeline of mode `once` runs as a batch
/// job.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Job {
    /// `max_parallel`: how many chunks are read at once, and how many writers a sink that takes
    /// parallel writes gets; [`DEFAULT_MAX_PARALLEL`] when 0, at most [`MAX_PARALLEL`].
    pub max_parallel: usize,
    /// `schedule`: cron's five fields or a descriptor ([`cron`]); none when empty.
    pub schedule: String,
    /// `time_zone`: an IANA name or `Local`; `UTC` when empty.
    pub time_zone: String,
}

fn or<T: PartialEq + Default>(v: T, def: T) -> T {
    if v == T::default() { def } else { v }
}

impl Pipeline {
    /// Whether the mode is `once`.
    #[must_use]
    pub fn once(&self) -> bool {
        self.mode == Mode::Once
    }

    /// `queue.max_records`, or its default.
    #[must_use]
    pub fn records(&self) -> usize {
        or(self.queue_records, DEFAULT_QUEUE_RECORDS)
    }

    /// `queue.max_bytes`, or its default.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        or(self.queue_bytes, DEFAULT_QUEUE_BYTES)
    }

    /// `checkpoint_interval`, or its default.
    #[must_use]
    pub fn interval(&self) -> Duration {
        or(self.checkpoint_interval, DEFAULT_CHECKPOINT)
    }

    /// `job.max_parallel`, or its default (fit's `SyncPipeline.Parallel`).
    #[must_use]
    pub fn parallel(&self) -> usize {
        match &self.job {
            Some(j) if j.max_parallel > 0 => j.max_parallel.min(MAX_PARALLEL),
            _ => DEFAULT_MAX_PARALLEL,
        }
    }

    /// The job's schedule and the name of its time zone (`UTC` when left out); `None` without
    /// one (fit's `SyncPipeline.Schedule`, the zone loaded by the caller).
    ///
    /// # Errors
    ///
    /// A schedule that does not parse, which the config's checks refuse first.
    pub fn schedule(&self) -> Result<Option<(cron::Schedule, &str)>, String> {
        let Some(j) = self.job.as_ref().filter(|j| !j.schedule.is_empty()) else {
            return Ok(None);
        };
        let tz = if j.time_zone.is_empty() {
            "UTC"
        } else {
            j.time_zone.as_str()
        };
        cron::parse(&j.schedule).map(|s| Some((s, tz)))
    }

    /// `retry.max_attempts`, or its default.
    #[must_use]
    pub fn attempts(&self) -> usize {
        or(self.max_attempts, DEFAULT_MAX_ATTEMPTS)
    }

    /// The wait before try `n`, the first try again being 1: `retry.backoff` doubled `n - 1`
    /// times, at most `retry.max_backoff` (fit's `SyncPipeline.Backoff`).
    #[must_use]
    pub fn backoff(&self, n: usize) -> Duration {
        let most = or(self.max_backoff, DEFAULT_MAX_BACKOFF);
        let mut b = or(self.backoff, DEFAULT_BACKOFF);
        for _ in 1..n {
            if b >= most {
                break;
            }
            b = b.saturating_mul(2);
        }
        b.min(most)
    }
}

/// A pipeline's `source`: a module of `sync.sources`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// `generate`, with its params.
    Generate(Generate),
    /// `wasm` (I172), with its params.
    Wasm(WasmSource),
    /// `file` (I173), with its params; the module is `akit-sync-file`'s.
    File(FileSource),
    /// `redis` (I193), with its params; the module is `akit-sync-redis`'s.
    Redis(RedisSource),
    /// `elasticsearch` (I176), with its params; the module is `akit-sync-elasticsearch`'s.
    Elasticsearch(ElasticsearchSource),
    /// `mongo` (I189), with its params; the module is `akit-sync-mongo`'s.
    Mongo(Box<MongoSource>),
    /// `kafka` (I192), with its params; the module is `akit-sync-kafka`'s.
    Kafka(KafkaSource),
    /// `rabbitmq` (I202), with its params; the module is `akit-sync-rabbitmq`'s.
    Rabbitmq(Box<RabbitSource>),
    /// `mqtt` (I205), with its params; the module is `akit-sync-mqtt`'s.
    Mqtt(Box<MqttSource>),
    /// `pulsar` (I204), with its params; the module is `akit-sync-pulsar`'s.
    Pulsar(PulsarSource),
    /// `mssql` (I207), with its params; the module is `akit-sync-mssql`'s.
    Mssql(Box<MssqlSource>),
    /// `mysql` (I181), with its params; the module is `akit-sync-mysql`'s.
    Mysql(Box<MysqlSource>),
    /// `clickhouse` (I177), with its params; the module is `akit-sync-clickhouse`'s.
    ClickHouse(ClickHouseSource),
    /// `http` (I178), with its params; the module is `akit-sync-http`'s.
    Http(HttpSource),
    /// `s3` (I194), with its params; the module is `akit-sync-s3`'s.
    S3(Box<S3Source>),
    /// `doris` (I209), with its params; the module is `akit-sync-doris`'s.
    Doris(DorisSource),
    /// `postgres` (I185), with its params; the module is `akit-sync-postgres`'s.
    Postgres(Box<PostgresSource>),
    /// `nats` (I203), with its params; the module is `akit-sync-nats`'s.
    Nats(Box<NatsSource>),
    /// `tidb` (I192b), with its params; the module is `akit-sync-tidb`'s.
    Tidb(Box<TidbSource>),
    /// Another module, for the sync runtime's registry to find.
    Module(Module),
}

impl Default for Source {
    fn default() -> Source {
        Source::Generate(Generate::default())
    }
}

impl Source {
    /// The module's name.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Source::Generate(_) => "generate",
            Source::Wasm(_) => "wasm",
            Source::File(_) => "file",
            Source::Redis(_) => "redis",
            Source::Elasticsearch(_) => "elasticsearch",
            Source::Mongo(_) => "mongo",
            Source::Kafka(_) => "kafka",
            Source::Rabbitmq(_) => "rabbitmq",
            Source::Mqtt(_) => "mqtt",
            Source::Pulsar(_) => "pulsar",
            Source::Mssql(_) => "mssql",
            Source::Mysql(_) => "mysql",
            Source::ClickHouse(_) => "clickhouse",
            Source::Http(_) => "http",
            Source::S3(_) => "s3",
            Source::Doris(_) => "doris",
            Source::Postgres(_) => "postgres",
            Source::Nats(_) => "nats",
            Source::Tidb(_) => "tidb",
            Source::Module(m) => &m.name,
        }
    }
}

/// A module reference this crate does not read the params of: the module's name and its params
/// as written.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Module {
    /// `module`.
    pub name: String,
    /// `params`, as written; `None` when left out.
    pub params: Option<Value>,
}

/// The source `generate`'s params, as fit's `fitsync.Generate`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Generate {
    /// `records`: how many records to make; 0 makes them without end.
    pub records: u64,
    /// `tx_size`: how many records a transaction holds; 0 or 1 makes each its own.
    pub tx_size: usize,
    /// `namespace`: `generate.records` when empty.
    pub namespace: String,
    /// `interval`: how long to wait after each transaction; none when zero.
    pub interval: Duration,
    /// `chunk_records`: in a job, the records split into chunks of this many (I174); not split
    /// when 0.
    pub chunk_records: u64,
}

/// One of a pipeline's `sinks`, or its `dead_letter`, as fit's `config.SyncSink`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sink {
    /// `name`: unique in its pipeline.
    pub name: String,
    /// `sink`: a module of `sync.sinks`.
    pub sink: SinkModule,
    /// `batch.max_records`: [`DEFAULT_BATCH_RECORDS`] when 0.
    pub batch_records: usize,
    /// `batch.max_bytes`: [`DEFAULT_BATCH_BYTES`] when 0.
    pub batch_bytes: u64,
    /// `batch.max_wait`: [`DEFAULT_BATCH_WAIT`] when zero.
    pub batch_wait: Duration,
}

impl Sink {
    /// `batch.max_records`, or its default.
    #[must_use]
    pub fn records(&self) -> usize {
        or(self.batch_records, DEFAULT_BATCH_RECORDS)
    }

    /// `batch.max_bytes`, or its default.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        or(self.batch_bytes, DEFAULT_BATCH_BYTES)
    }

    /// `batch.max_wait`, or its default.
    #[must_use]
    pub fn wait(&self) -> Duration {
        or(self.batch_wait, DEFAULT_BATCH_WAIT)
    }
}

/// A sink's module.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SinkModule {
    /// `memory`, with its params.
    Memory(Memory),
    /// `stdout`, which takes no params.
    #[default]
    Stdout,
    /// `wasm` (I172), with its params.
    Wasm(WasmSink),
    /// `file` (I173), with its params; the module is `akit-sync-file`'s.
    File(FileSink),
    /// `elasticsearch` (I175), with its params; the module is `akit-sync-elasticsearch`'s.
    Elasticsearch(ElasticsearchSink),
    /// `redis` (I193), with its params; the module is `akit-sync-redis`'s.
    Redis(RedisSink),
    /// `mongo` (I190), with its params; the module is `akit-sync-mongo`'s.
    Mongo(Box<MongoSink>),
    /// `kafka` (I192), with its params; the module is `akit-sync-kafka`'s.
    Kafka(KafkaSink),
    /// `rabbitmq` (I202), with its params; the module is `akit-sync-rabbitmq`'s.
    Rabbitmq(Box<RabbitSink>),
    /// `mqtt` (I205), with its params; the module is `akit-sync-mqtt`'s.
    Mqtt(Box<MqttSink>),
    /// `pulsar` (I204), with its params; the module is `akit-sync-pulsar`'s.
    Pulsar(PulsarSink),
    /// `mssql` (I208), with its params; the module is `akit-sync-mssql`'s.
    Mssql(Box<MssqlSink>),
    /// `mysql` (I183), with its params; the module is `akit-sync-mysql`'s.
    Mysql(Box<MysqlSink>),
    /// `clickhouse` (I177), with its params; the module is `akit-sync-clickhouse`'s.
    ClickHouse(ClickHouseSink),
    /// `http` (I178), with its params; the module is `akit-sync-http`'s.
    Http(HttpSink),
    /// `s3` (I194), with its params; the module is `akit-sync-s3`'s.
    S3(Box<S3Sink>),
    /// `doris` (I209), with its params; the module is `akit-sync-doris`'s.
    Doris(DorisSink),
    /// `loki` (I210), with its params; the module is `akit-sync-loki`'s.
    Loki(Box<LokiSink>),
    /// `otlp_logs` (I210), with its params; the module is `akit-sync-otlp`'s.
    OtlpLogs(Box<OtlpLogsSink>),
    /// `influxdb` (I211), with its params; the module is `akit-sync-influxdb`'s.
    Influxdb(Box<InfluxSink>),
    /// `tdengine` (I211), with its params; the module is `akit-sync-tdengine`'s.
    Tdengine(Box<TdengineSink>),
    /// `qdrant` (I212), with its params; the module is `akit-sync-qdrant`'s.
    Qdrant(Box<QdrantSink>),
    /// `milvus` (I212), with its params; the module is `akit-sync-milvus`'s.
    Milvus(Box<MilvusSink>),
    /// `postgres` (I187), with its params; the module is `akit-sync-postgres`'s.
    Postgres(Box<PostgresSink>),
    /// `nats` (I203), with its params; the module is `akit-sync-nats`'s.
    Nats(Box<NatsSink>),
    /// `dead_letters` (I196, fit's I189), with its params: only a pipeline's `dead_letter` sink;
    /// the sync runtime's own.
    DeadLetters(DeadLetters),
    /// Another module, for the sync runtime's registry to find.
    Module(Module),
}

/// What a full `dead_letters` sink does with a dead letter that does not fit (fit's
/// `when_full`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WhenFull {
    /// Its write fails: after its attempts the pipeline stops, its checkpoint before the record,
    /// and nothing is lost.
    #[default]
    Refuse,
    /// The oldest dead letters are dropped to make room, and counted.
    DropOldest,
}

/// The sink `dead_letters`'s params, as fit's `fitsync.DeadLetters` (I196, fit's I189): a
/// pipeline's dead letters kept in a file of `state_dir`, bounded.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeadLetters {
    /// `path`: the file, a relative one under `state_dir`;
    /// `<state_dir>/<pipeline>.dead_letters.jsonl` when empty.
    pub path: String,
    /// `max_records`: the most dead letters kept; 10,000 when 0.
    pub max_records: usize,
    /// `max_bytes`: the most bytes of dead letters kept, as their lines; 64 MiB when 0.
    pub max_bytes: u64,
    /// `when_full`.
    pub when_full: WhenFull,
}

impl SinkModule {
    /// The module's name.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            SinkModule::Memory(_) => "memory",
            SinkModule::Stdout => "stdout",
            SinkModule::Wasm(_) => "wasm",
            SinkModule::File(_) => "file",
            SinkModule::Elasticsearch(_) => "elasticsearch",
            SinkModule::Redis(_) => "redis",
            SinkModule::Mongo(_) => "mongo",
            SinkModule::Kafka(_) => "kafka",
            SinkModule::Rabbitmq(_) => "rabbitmq",
            SinkModule::Mqtt(_) => "mqtt",
            SinkModule::Pulsar(_) => "pulsar",
            SinkModule::Mssql(_) => "mssql",
            SinkModule::Mysql(_) => "mysql",
            SinkModule::ClickHouse(_) => "clickhouse",
            SinkModule::Http(_) => "http",
            SinkModule::S3(_) => "s3",
            SinkModule::Doris(_) => "doris",
            SinkModule::Loki(_) => "loki",
            SinkModule::OtlpLogs(_) => "otlp_logs",
            SinkModule::Influxdb(_) => "influxdb",
            SinkModule::Tdengine(_) => "tdengine",
            SinkModule::Qdrant(_) => "qdrant",
            SinkModule::Milvus(_) => "milvus",
            SinkModule::Postgres(_) => "postgres",
            SinkModule::Nats(_) => "nats",
            SinkModule::DeadLetters(_) => "dead_letters",
            SinkModule::Module(m) => &m.name,
        }
    }
}

/// The sink `memory`'s params, as fit's `fitsync.Memory`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Memory {
    /// `store`: the store's name; `default` when empty.
    pub store: String,
    /// `max_records`: [`DEFAULT_MEMORY_RECORDS`] when 0.
    pub max_records: usize,
}

const SYNC_FIELDS: &[&str] = &["state_dir", "pipelines"];
const SYNC_PIPELINE_FIELDS: &[&str] = &[
    "name",
    "source",
    "transforms",
    "sinks",
    "mode",
    "on_error",
    "dead_letter",
    "checkpoint_interval",
    "queue",
    "retry",
    "job",
];
const SYNC_JOB_FIELDS: &[&str] = &["max_parallel", "schedule", "time_zone"];
const SYNC_MODULE_FIELDS: &[&str] = &["module", "params"];
const SYNC_SINK_FIELDS: &[&str] = &["name", "sink", "batch"];
const SYNC_BATCH_FIELDS: &[&str] = &["max_records", "max_bytes", "max_wait"];
const SYNC_QUEUE_FIELDS: &[&str] = &["max_records", "max_bytes"];
const SYNC_RETRY_FIELDS: &[&str] = &["max_attempts", "backoff", "max_backoff"];
const GENERATE_FIELDS: &[&str] = &[
    "records",
    "tx_size",
    "namespace",
    "interval",
    "chunk_records",
];
const MEMORY_SINK_FIELDS: &[&str] = &["store", "max_records"];
const DEAD_LETTERS_FIELDS: &[&str] = &["path", "max_records", "max_bytes", "when_full"];
/// fit's sources (`sync.sources`) akit does not have yet: none since `pulsar`.
const FIT_SYNC_SOURCES: &[&str] = &[];
/// fit's sinks (`sync.sinks`) akit does not have yet: none since `pulsar`.
const FIT_SYNC_SINKS: &[&str] = &[];
/// fit's transforms (`sync.transforms`) akit does not have yet none since `embed`.
const FIT_SYNC_TRANSFORMS: &[&str] = &[];

fn bad_name(s: &str) -> String {
    crate::model::bad_name(s)
}

/// Decodes `sync`, with fit's checks (`checkSync`).
pub(crate) fn sync(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Sync> {
    let mut o = d.object(n, path)?;
    let mut s = Sync::default();
    if let Some(v) = o.require(d, "state_dir") {
        s.state_dir = d.string(v, &o.at("state_dir")).unwrap_or_default();
        if s.state_dir.trim().is_empty() {
            d.error(v.off, &o.at("state_dir"), "state_dir may not be empty");
        }
    }
    if let Some(v) = o.take("pipelines") {
        let got = d.array(v, &o.at("pipelines"), |d, n, p| {
            pipeline(d, n, p).map(|x| (x, n.off, p.to_owned()))
        });
        let mut seen: Vec<String> = Vec::new();
        for (p, off, at) in got {
            if crate::model::valid_name(&p.name) {
                if seen.contains(&p.name) {
                    d.error(
                        off,
                        &join_field(&at, "name"),
                        format!("another pipeline is already named {:?}", p.name),
                    );
                }
                seen.push(p.name.clone());
            }
            s.pipelines.push(p);
        }
    }
    o.finish(d, SYNC_FIELDS, &[]);
    Some(s)
}

fn name_of(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> String {
    let Some(v) = o.require(d, "name") else {
        return String::new();
    };
    let name = d.string(v, &o.at("name")).unwrap_or_default();
    if !crate::model::valid_name(&name) {
        d.error(v.off, &o.at("name"), bad_name(&name));
    }
    name
}

fn pipeline(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Pipeline> {
    let mut o = d.object(n, path)?;
    let mut p = Pipeline {
        name: name_of(d, &mut o),
        ..Pipeline::default()
    };
    if let Some(v) = o.require(d, "source") {
        p.source = source(d, v, &o.at("source")).unwrap_or_default();
    }
    if let Some(v) = o.take("transforms") {
        let mut at_of = Vec::new();
        p.transforms = d.array(v, &o.at("transforms"), |d, n, at| {
            let (name, params, off, pp) = module_ref(d, n, at, "transform", FIT_SYNC_TRANSFORMS)?;
            let (t, fields_off) = if name == "wasm" {
                (Transform::Wasm(wasm::transform(d, params, off, &pp)), off)
            } else {
                transform::read(d, name, params, off, &pp)
            };
            at_of.push((at.to_owned(), fields_off));
            Some(t)
        });
        transform::check_chain(d, &p.transforms, &at_of);
    }
    let mut sink_at: Vec<(usize, String)> = Vec::new();
    if let Some(v) = o.require(d, "sinks") {
        let sp = o.at("sinks");
        p.sinks = d.array(v, &sp, |d, n, at| {
            let s = sink(d, n, at)?;
            sink_at.push((n.off, at.to_owned()));
            Some(s)
        });
        if p.sinks.is_empty() && matches!(v.kind, Kind::Array(_)) {
            d.error(v.off, &sp, "a pipeline needs at least one sink");
        }
    }
    if let Some(v) = o.take("mode") {
        if let Some(m) = d.string(v, &o.at("mode")) {
            match m.as_str() {
                "stream" => p.mode = Mode::Stream,
                "once" => p.mode = Mode::Once,
                _ => d.error(
                    v.off,
                    &o.at("mode"),
                    format!("{m:?} is not one of \"stream\", \"once\""),
                ),
            }
        }
    }
    let mut on_error_at = o.off;
    if let Some(v) = o.take("on_error") {
        on_error_at = v.off;
        if let Some(m) = d.string(v, &o.at("on_error")) {
            match m.as_str() {
                "stop" => p.on_error = OnError::Stop,
                "skip" => p.on_error = OnError::Skip,
                "dead_letter" => p.on_error = OnError::DeadLetter,
                _ => d.error(
                    v.off,
                    &o.at("on_error"),
                    format!("{m:?} is not one of \"stop\", \"skip\", \"dead_letter\""),
                ),
            }
        }
    }
    let mut dead_letter_at = o.off;
    if let Some(v) = o.take("dead_letter") {
        dead_letter_at = v.off;
        let at = o.at("dead_letter");
        p.dead_letter = sink(d, v, &at);
        if p.dead_letter.is_some() {
            sink_at.push((v.off, at));
        }
    }
    // Sink names unique across the sinks and the dead letter sink.
    let mut seen: Vec<&str> = Vec::new();
    for (s, (off, at)) in p.sinks.iter().zip(&sink_at) {
        if matches!(s.sink, SinkModule::DeadLetters(_)) {
            d.error(
                *off,
                &join_field(at, "sink"),
                "dead_letters is only a pipeline's dead_letter sink",
            );
        }
    }
    for (s, (off, at)) in p.sinks.iter().chain(p.dead_letter.iter()).zip(&sink_at) {
        if crate::model::valid_name(&s.name) {
            if seen.contains(&s.name.as_str()) {
                d.error(
                    *off,
                    &join_field(at, "name"),
                    format!(
                        "another sink of pipeline {:?} is already named {:?}",
                        p.name, s.name
                    ),
                );
            }
            seen.push(&s.name);
        }
    }
    match (p.on_error, &p.dead_letter) {
        (OnError::DeadLetter, None) => d.error(
            on_error_at,
            &o.at("on_error"),
            "on_error dead_letter needs a dead_letter sink",
        ),
        (OnError::Stop | OnError::Skip, Some(_)) => d.error(
            dead_letter_at,
            &o.at("dead_letter"),
            "a dead_letter sink is used only with on_error dead_letter",
        ),
        _ => {}
    }
    p.checkpoint_interval = duration(d, &mut o, "checkpoint_interval");
    if let Some(v) = o.take("queue") {
        if let Some(mut q) = d.object(v, &o.at("queue")) {
            p.queue_records = count(d, &mut q, "max_records", i64::MAX);
            p.queue_bytes = bytes(d, &mut q, "max_bytes");
            q.finish(d, SYNC_QUEUE_FIELDS, &[]);
        }
    }
    if let Some(v) = o.take("retry") {
        if let Some(mut r) = d.object(v, &o.at("retry")) {
            let max = i64::try_from(MAX_ATTEMPTS).unwrap_or(i64::MAX);
            p.max_attempts = count(d, &mut r, "max_attempts", max);
            p.backoff = duration(d, &mut r, "backoff");
            let most_at = r.take("max_backoff").map(|v| {
                p.max_backoff = d.duration(v, &r.at("max_backoff")).unwrap_or_default();
                v.off
            });
            if let Some(off) = most_at {
                if !p.backoff.is_zero() && !p.max_backoff.is_zero() && p.max_backoff < p.backoff {
                    d.error(
                        off,
                        &r.at("max_backoff"),
                        format!(
                            "max_backoff {} is shorter than backoff {}",
                            crate::duration::format(p.max_backoff),
                            crate::duration::format(p.backoff)
                        ),
                    );
                }
            }
            r.finish(d, SYNC_RETRY_FIELDS, &[]);
        }
    }
    if let Some(v) = o.take("job") {
        let at = o.at("job");
        if let Some(mut j) = d.object(v, &at) {
            let mut job = Job {
                max_parallel: count(
                    d,
                    &mut j,
                    "max_parallel",
                    i64::try_from(MAX_PARALLEL).unwrap_or(i64::MAX),
                ),
                ..Job::default()
            };
            if let Some((s, off)) = text_at(d, &mut j, "schedule") {
                if !s.is_empty() {
                    if let Err(e) = cron::parse(&s) {
                        d.error(off, &j.at("schedule"), e);
                    }
                }
                job.schedule = s;
            }
            if let Some((tz, off)) = text_at(d, &mut j, "time_zone") {
                if !tz.is_empty() && !crate::channels::zone_name_form(&tz) {
                    d.error(
                        off,
                        &j.at("time_zone"),
                        format!(
                            "{tz:?} is not a time zone: an IANA name, as Asia/Shanghai, or Local"
                        ),
                    );
                }
                job.time_zone = tz;
            }
            j.finish(d, SYNC_JOB_FIELDS, &[]);
            if !p.once() {
                d.error(v.off, &at, "job is for pipelines of mode once");
            }
            p.job = Some(job);
        }
    }
    o.finish(d, SYNC_PIPELINE_FIELDS, &[]);
    Some(p)
}

/// A module reference: its name, checked against fit's modules of `kind` akit does not have
/// yet (`fit_only`), and its params. `None` when it is refused.
fn module_ref<'n>(
    d: &mut Decoder<'_>,
    n: &'n Node,
    path: &str,
    kind: &str,
    fit_only: &[&str],
) -> Option<(String, Option<&'n Node>, usize, String)> {
    let mut o = d.object(n, path)?;
    let module = o
        .require(d, "module")
        .and_then(|v| d.string(v, &o.at("module")).map(|s| (v.off, s)));
    let params = o.take("params");
    let params_path = o.at("params");
    let module_path = o.at("module");
    o.finish(d, SYNC_MODULE_FIELDS, &[]);
    let (off, name) = module?;
    if name.is_empty() {
        d.error(off, &module_path, "the module name is empty");
        return None;
    }
    if fit_only.contains(&name.as_str()) {
        d.not_yet(off, &module_path, &format!("the {name:?} {kind}"));
        return None;
    }
    if let Some(p) = params {
        if !matches!(p.kind, Kind::Object(_) | Kind::Null) {
            d.error(
                p.off,
                &params_path,
                format!("expected an object, got {}", p.kind.name()),
            );
            return None;
        }
    }
    Some((name, params, off, params_path))
}

/// The params of a module akit reads: an object, or nothing.
fn params<'n>(d: &mut Decoder<'_>, params: Option<&'n Node>, path: &str) -> Option<Obj<'n>> {
    match params {
        Some(n) if !matches!(n.kind, Kind::Null) => d.object(n, path),
        _ => None,
    }
}

fn source(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Source> {
    let (name, p, off, pp) = module_ref(d, n, path, "source", FIT_SYNC_SOURCES)?;
    if name == "wasm" {
        return Some(Source::Wasm(wasm::source(d, p, off, &pp)));
    }
    if name == "file" {
        return Some(Source::File(file::source(d, p, off, &pp)));
    }
    if name == "redis" {
        return Some(Source::Redis(redis::source(d, p, off, &pp)));
    }
    if name == "elasticsearch" {
        return Some(Source::Elasticsearch(elasticsearch::source(d, p, off, &pp)));
    }
    if name == "mongo" {
        return Some(Source::Mongo(Box::new(mongo::source(d, p, off, &pp))));
    }
    if name == "kafka" {
        return Some(Source::Kafka(kafka::source(d, p, off, &pp)));
    }
    if name == "rabbitmq" {
        return Some(Source::Rabbitmq(Box::new(rabbitmq::source(d, p, off, &pp))));
    }
    if name == "mqtt" {
        return Some(Source::Mqtt(Box::new(mqtt::source(d, p, off, &pp))));
    }
    if name == "pulsar" {
        return Some(Source::Pulsar(pulsar::source(d, p, off, &pp)));
    }
    if name == "mssql" {
        return Some(Source::Mssql(Box::new(mssql::source(d, p, off, &pp))));
    }
    if name == "mysql" {
        return Some(Source::Mysql(Box::new(mysql::source(d, p, off, &pp))));
    }
    if name == "clickhouse" {
        return Some(Source::ClickHouse(clickhouse::source(d, p, off, &pp)));
    }
    if name == "http" {
        return Some(Source::Http(http::source(d, p, off, &pp)));
    }
    if name == "s3" {
        return Some(Source::S3(Box::new(s3::source(d, p, off, &pp))));
    }
    if name == "doris" {
        return Some(Source::Doris(doris::source(d, p, off, &pp)));
    }
    if name == "postgres" {
        return Some(Source::Postgres(Box::new(postgres::source(d, p, off, &pp))));
    }
    if name == "nats" {
        return Some(Source::Nats(Box::new(nats::source(d, p, off, &pp))));
    }
    if name == "tidb" {
        return Some(Source::Tidb(Box::new(tidb::source(d, p, off, &pp))));
    }
    if name != "generate" {
        return Some(Source::Module(Module {
            name,
            params: p.cloned().map(Value::from_node),
        }));
    }
    let mut g = Generate::default();
    if let Some(mut o) = params(d, p, &pp) {
        if let Some(v) = o.take("records") {
            g.records = d
                .int(v, &o.at("records"), 0, i64::MAX)
                .and_then(|n| u64::try_from(n).ok())
                .unwrap_or(0);
        }
        let max = i64::try_from(MAX_GENERATE_TX).unwrap_or(i64::MAX);
        g.tx_size = count(d, &mut o, "tx_size", max);
        if let Some((s, _)) = text_at(d, &mut o, "namespace") {
            g.namespace = s;
        }
        g.interval = duration(d, &mut o, "interval");
        if let Some(v) = o.take("chunk_records") {
            g.chunk_records = d
                .int(v, &o.at("chunk_records"), 0, i64::MAX)
                .and_then(|n| u64::try_from(n).ok())
                .unwrap_or(0);
        }
        o.finish(d, GENERATE_FIELDS, &[]);
    }
    Some(Source::Generate(g))
}

fn sink(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<Sink> {
    let mut o = d.object(n, path)?;
    let mut s = Sink {
        name: name_of(d, &mut o),
        ..Sink::default()
    };
    // A sink whose module is refused is kept, for the checks of its name.
    if let Some(v) = o.require(d, "sink") {
        if let Some(m) = sink_module(d, v, &o.at("sink")) {
            s.sink = m;
        }
    }
    if let Some(v) = o.take("batch") {
        if let Some(mut b) = d.object(v, &o.at("batch")) {
            s.batch_records = count(d, &mut b, "max_records", i64::MAX);
            s.batch_bytes = bytes(d, &mut b, "max_bytes");
            s.batch_wait = duration(d, &mut b, "max_wait");
            b.finish(d, SYNC_BATCH_FIELDS, &[]);
        }
    }
    o.finish(d, SYNC_SINK_FIELDS, &[]);
    Some(s)
}

fn sink_module(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<SinkModule> {
    let (name, p, off, pp) = module_ref(d, n, path, "sink", FIT_SYNC_SINKS)?;
    match name.as_str() {
        "wasm" => Some(SinkModule::Wasm(wasm::sink(d, p, off, &pp))),
        "file" => Some(SinkModule::File(file::sink(d, p, off, &pp))),
        "mongo" => Some(SinkModule::Mongo(Box::new(mongo::sink(d, p, off, &pp)))),
        "mssql" => Some(SinkModule::Mssql(Box::new(mssql::sink(d, p, off, &pp)))),
        "mysql" => Some(SinkModule::Mysql(Box::new(mysql::sink(d, p, off, &pp)))),
        "elasticsearch" => Some(SinkModule::Elasticsearch(elasticsearch::sink(
            d, p, off, &pp,
        ))),
        "redis" => Some(SinkModule::Redis(redis::sink(d, p, off, &pp))),
        "kafka" => Some(SinkModule::Kafka(kafka::sink(d, p, off, &pp))),
        "rabbitmq" => Some(SinkModule::Rabbitmq(Box::new(rabbitmq::sink(
            d, p, off, &pp,
        )))),
        "mqtt" => Some(SinkModule::Mqtt(Box::new(mqtt::sink(d, p, off, &pp)))),
        "pulsar" => Some(SinkModule::Pulsar(pulsar::sink(d, p, off, &pp))),
        "clickhouse" => Some(SinkModule::ClickHouse(clickhouse::sink(d, p, off, &pp))),
        "http" => Some(SinkModule::Http(http::sink(d, p, off, &pp))),
        "s3" => Some(SinkModule::S3(Box::new(s3::sink(d, p, off, &pp)))),
        "doris" => Some(SinkModule::Doris(doris::sink(d, p, off, &pp))),
        "loki" => Some(SinkModule::Loki(Box::new(loki::sink(d, p, off, &pp)))),
        "otlp_logs" => Some(SinkModule::OtlpLogs(Box::new(otlp::sink(d, p, off, &pp)))),
        "influxdb" => Some(SinkModule::Influxdb(Box::new(influxdb::sink(
            d, p, off, &pp,
        )))),
        "tdengine" => Some(SinkModule::Tdengine(Box::new(tdengine::sink(
            d, p, off, &pp,
        )))),
        "qdrant" => Some(SinkModule::Qdrant(Box::new(qdrant::sink(d, p, off, &pp)))),
        "milvus" => Some(SinkModule::Milvus(Box::new(milvus::sink(d, p, off, &pp)))),
        "postgres" => Some(SinkModule::Postgres(Box::new(postgres::sink(
            d, p, off, &pp,
        )))),
        "nats" => Some(SinkModule::Nats(Box::new(nats::sink(d, p, off, &pp)))),
        "memory" => {
            let mut m = Memory::default();
            if let Some(mut o) = params(d, p, &pp) {
                if let Some((s, _)) = text_at(d, &mut o, "store") {
                    m.store = s;
                }
                m.max_records = count(d, &mut o, "max_records", i64::MAX);
                o.finish(d, MEMORY_SINK_FIELDS, &[]);
            }
            Some(SinkModule::Memory(m))
        }
        "dead_letters" => {
            let mut c = DeadLetters::default();
            if let Some(mut o) = params(d, p, &pp) {
                if let Some((s, _)) = text_at(d, &mut o, "path") {
                    c.path = s;
                }
                c.max_records = count(d, &mut o, "max_records", i64::MAX);
                c.max_bytes = bytes(d, &mut o, "max_bytes");
                if let Some(i) =
                    transform::one_of(d, &mut o, "when_full", &["refuse", "drop_oldest"])
                {
                    c.when_full = if i == 1 {
                        WhenFull::DropOldest
                    } else {
                        WhenFull::Refuse
                    };
                }
                o.finish(d, DEAD_LETTERS_FIELDS, &[]);
            }
            Some(SinkModule::DeadLetters(c))
        }
        "stdout" => {
            if let Some(o) = params(d, p, &pp) {
                o.finish(d, &[], &[]);
            }
            Some(SinkModule::Stdout)
        }
        _ => Some(SinkModule::Module(Module {
            name,
            params: p.cloned().map(Value::from_node),
        })),
    }
}

#[cfg(test)]
mod tests;
