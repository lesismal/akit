//! The client (fit's `client.go`, `produce.go`, `fetch.go`, `offsets.go` and `admin.go`): the
//! cluster's metadata, kept for routing and read again when stale; connections to the brokers,
//! one for produce, metadata and offsets and one for fetches, dialled when first needed and again
//! once they break; and calls to many partitions, grouped by their leaders, every leader's request
//! written before the first response is read, retried with fit's backoff while their errors may
//! pass.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use akit_sync::Ctx;
use akit_sync_net::Net;

use super::batch::{AbortedTxn, BatchReader, KRecord, append_batch};
use super::compress::Compression;
use super::conn::{
    API_CREATE_TOPICS, API_DELETE_TOPICS, API_FETCH, API_LIST_OFFSETS, API_METADATA, API_PRODUCE,
    BrokerConn, ConnConfig, after,
};
use super::encoding::{Decoder, Encoder, SHORT};
use super::errors::{Code, Error, code_err};
use super::sasl::{SASL_PLAIN, SASL_SCRAM_SHA256, SASL_SCRAM_SHA512, Sasl};

/// The client's settings (fit's `Config`); [`Client::new`] fills the zero values.
#[derive(Clone, Default)]
pub struct Config {
    /// The bootstrap brokers' `host:port` addresses.
    pub brokers: Vec<String>,
    /// The client's name in brokers' logs and quotas: `akit` when empty.
    pub client_id: String,
    /// TLS for every connection, when set.
    pub tls: Option<akio::tls::ClientConfig>,
    /// The name the brokers' certificates are checked for: each broker's host when empty.
    pub server_name: String,
    /// SASL for every connection, when set.
    pub sasl: Option<Sasl>,
    /// A connection's dial, TLS and SASL: 10s when zero.
    pub dial_timeout: Duration,
    /// An answer, beyond the time the broker is asked to wait: 30s when zero.
    pub request_timeout: Duration,
    /// How long a call retries what may pass: 30s when zero.
    pub retry_for: Duration,
    /// The first wait between attempts, doubling to 1s: 100ms when zero.
    pub retry_backoff: Duration,
    /// Metadata older than this is read again: 5m when zero.
    pub metadata_max_age: Duration,
    /// The largest response: 128 MiB when 0.
    pub max_response_bytes: usize,
    /// The largest batch, decompressed: 64 MiB when 0.
    pub max_batch_bytes: usize,
    /// Lets a metadata request create the topics it names, when the brokers allow that.
    pub allow_auto_topic_creation: bool,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("brokers", &self.brokers)
            .field("client_id", &self.client_id)
            .field("tls", &self.tls.is_some())
            .field("sasl", &self.sasl)
            .finish_non_exhaustive()
    }
}

/// A broker as metadata names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Broker {
    /// Its node ID.
    pub node_id: i32,
    /// Its host.
    pub host: String,
    /// Its port.
    pub port: i32,
    /// Its rack, when it has one.
    pub rack: String,
}

impl Broker {
    /// The broker's `host:port`.
    #[must_use]
    pub fn addr(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

/// A partition's leader and replicas; `leader` is -1 while it has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartitionMetadata {
    /// The partition.
    pub partition: i32,
    /// The broker's error for it.
    pub err: Option<Error>,
    /// Its leader's node ID.
    pub leader: i32,
    /// Its leader's epoch.
    pub leader_epoch: i32,
    /// Its replicas.
    pub replicas: Vec<i32>,
    /// Its in-sync replicas.
    pub isr: Vec<i32>,
    /// Its replicas offline.
    pub offline: Vec<i32>,
}

/// A topic's partitions; `err` is the broker's error for the topic
/// (`UNKNOWN_TOPIC_OR_PARTITION` for one that does not exist).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopicMetadata {
    /// The topic.
    pub name: String,
    /// The broker's error for it.
    pub err: Option<Error>,
    /// Whether it is Kafka's own.
    pub internal: bool,
    /// Its partitions, by their numbers.
    pub partitions: Vec<PartitionMetadata>,
}

/// The cluster's brokers and the topics asked about.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Metadata {
    /// The cluster's ID.
    pub cluster_id: String,
    /// The controller's node ID.
    pub controller_id: i32,
    /// The brokers.
    pub brokers: Vec<Broker>,
    /// The topics.
    pub topics: Vec<TopicMetadata>,
}

impl Metadata {
    /// The topic's metadata.
    #[must_use]
    pub fn topic(&self, name: &str) -> Option<&TopicMetadata> {
        self.topics.iter().find(|t| t.name == name)
    }
}

/// How many replicas must have a produced batch before the broker answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Acks {
    /// Every in-sync replica (the default).
    #[default]
    All,
    /// The leader alone.
    Leader,
    /// No answer: the call returns once the batch is written, with no offset.
    None,
}

impl Acks {
    fn wire(self) -> i16 {
        match self {
            Acks::All => -1,
            Acks::Leader => 1,
            Acks::None => 0,
        }
    }
}

/// A produce call's settings.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProduceOptions {
    /// The acknowledgements waited for.
    pub acks: Acks,
    /// The batches' codec.
    pub compression: Compression,
    /// The codec's level: gzip 1 to 9, zstd 1 to 22; 0 the codec's default.
    pub level: i32,
    /// How long the broker waits for the replicas: 30s when zero.
    pub timeout: Duration,
}

/// Records for one partition, sent as one record batch.
#[derive(Debug, Clone, Default)]
pub struct ProduceBatch {
    /// The topic.
    pub topic: String,
    /// The partition.
    pub partition: i32,
    /// The records.
    pub records: Vec<KRecord>,
}

/// A batch's outcome: the offset of its first record (-1 with [`Acks::None`]), the broker's time
/// with `LogAppendTime`, or its error.
#[derive(Debug, Clone, Default)]
pub struct ProduceResult {
    /// The offset of the batch's first record.
    pub base_offset: i64,
    /// The broker's time (ms), for a topic with `LogAppendTime`.
    pub log_append_time: Option<i64>,
    /// The batch's error.
    pub err: Option<Error>,
}

/// A fetch call's settings.
#[derive(Debug, Clone, Copy, Default)]
pub struct FetchOptions {
    /// How long a broker waits for `min_bytes`: 500ms when zero.
    pub max_wait: Duration,
    /// What a broker waits for before answering: 1 when 0.
    pub min_bytes: i32,
    /// An answer of one broker: 50 MiB when 0.
    pub max_bytes: i32,
    /// A partition's part of an answer: 1 MiB when 0 (a partition's first batch comes whole).
    pub partition_max_bytes: i32,
    /// Only committed transactions' records, up to the last stable offset.
    pub read_committed: bool,
}

/// A partition to read from `offset` on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchPartition {
    /// The topic.
    pub topic: String,
    /// The partition.
    pub partition: i32,
    /// The offset to read from.
    pub offset: i64,
}

/// What a partition gave: its records at or after the offset asked, and the offset to ask for
/// next (past the last whole batch read, or the offset asked when nothing came).
#[derive(Debug, Clone, Default)]
pub struct FetchResult {
    /// The records.
    pub records: Vec<KRecord>,
    /// The offset to ask for next.
    pub next_offset: i64,
    /// The high watermark.
    pub high_watermark: i64,
    /// The last stable offset.
    pub last_stable_offset: i64,
    /// The log's start offset.
    pub log_start_offset: i64,
    /// The partition's error: `OFFSET_OUT_OF_RANGE` when the offset is not in the log, for the
    /// caller to decide where to start.
    pub err: Option<Error>,
}

/// The next offset to be written (or, read committed, the last stable offset).
pub const OFFSET_LATEST: i64 = -1;
/// The first offset in the log.
pub const OFFSET_EARLIEST: i64 = -2;

/// A topic to create; 0 partitions or replication factor take the brokers' defaults.
#[derive(Debug, Clone, Default)]
pub struct TopicSpec {
    /// The name.
    pub name: String,
    /// The partitions.
    pub partitions: i32,
    /// The replication factor.
    pub replication_factor: i16,
    /// The topic's configs, by name.
    pub configs: BTreeMap<String, String>,
}

/// A slot of a broker's connection: `None` until dialled, or once it broke.
type Slot = Arc<Mutex<Option<BrokerConn>>>;

#[derive(Default)]
struct State {
    brokers: HashMap<i32, String>,
    meta: Option<Metadata>,
    meta_at: Option<Instant>,
    stale: bool,
    topics: BTreeSet<String>,
}

/// A connection to a Kafka cluster, used by many threads; calls to different brokers run in
/// parallel.
pub struct Client {
    cfg: Config,
    conn: ConnConfig,
    state: Mutex<State>,
    slots: Mutex<HashMap<(String, bool), Slot>>,
    /// One metadata request at a time.
    meta_lock: Mutex<()>,
    closed: std::sync::atomic::AtomicBool,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("cfg", &self.cfg)
            .finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One request a routed call writes on a broker.
pub(crate) struct Request {
    api: i16,
    version: i16,
    body: Vec<u8>,
    /// A response comes (not for a produce without acknowledgements).
    expect: bool,
    /// How long the broker is asked to wait, beyond the request timeout.
    wait: Duration,
}

/// A partition a routed call works on.
type Part = (String, i32);

/// What makes a routed call's request on a broker, for the indexes it carries.
type Build<'a> = dyn FnMut(&BrokerConn, &[usize]) -> Result<Request, Error> + 'a;
/// What parses a routed call's response: an error for each index (`None` when done).
type Parse<'a> = dyn FnMut(&BrokerConn, i16, &[u8], &[usize]) -> Vec<Option<Error>> + 'a;
/// A partition's offset and its record's time, or its error.
pub type Offsets = Vec<Result<(i64, i64), Error>>;

fn put<T>(v: &mut [T], i: usize, x: T) {
    if let Some(s) = v.get_mut(i) {
        *s = x;
    }
}

fn fill(n: usize, e: &Error) -> Vec<Option<Error>> {
    vec![Some(e.clone()); n]
}

/// The indexes of `idx` grouped by topic, in their first appearance's order.
fn by_topic<'a>(idx: &[usize], topic: impl Fn(usize) -> &'a str) -> Vec<(&'a str, Vec<usize>)> {
    let mut out: Vec<(&str, Vec<usize>)> = Vec::new();
    for &i in idx {
        let t = topic(i);
        match out.iter_mut().find(|(n, _)| *n == t) {
            Some((_, v)) => v.push(i),
            None => out.push((t, vec![i])),
        }
    }
    out
}

fn i32_of(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

fn millis(d: Duration) -> i32 {
    i32::try_from(d.as_millis()).unwrap_or(i32::MAX)
}

impl Client {
    /// A client of `cfg`, its connections dialled by `net`'s engine when first used.
    ///
    /// # Errors
    ///
    /// No brokers, a broker that is not a host and port, or a SASL mechanism the client does not
    /// speak.
    pub fn new(mut cfg: Config, net: Net) -> Result<Client, Error> {
        if cfg.brokers.is_empty() {
            return Err(Error::Other("kafka: no brokers".to_owned()));
        }
        for b in &cfg.brokers {
            akit_sync_net::host_port(b)
                .map_err(|e| Error::Other(format!("kafka: broker {b:?}: {e}")))?;
        }
        if let Some(s) = &cfg.sasl {
            if ![SASL_PLAIN, SASL_SCRAM_SHA256, SASL_SCRAM_SHA512].contains(&s.mechanism.as_str()) {
                return Err(Error::Other(format!(
                    "kafka: SASL mechanism {:?} (PLAIN, SCRAM-SHA-256, SCRAM-SHA-512)",
                    s.mechanism
                )));
            }
        }
        let def = |d: &mut Duration, v: Duration| {
            if d.is_zero() {
                *d = v;
            }
        };
        def(&mut cfg.dial_timeout, Duration::from_secs(10));
        def(&mut cfg.request_timeout, Duration::from_secs(30));
        def(&mut cfg.retry_for, Duration::from_secs(30));
        def(&mut cfg.retry_backoff, Duration::from_millis(100));
        def(&mut cfg.metadata_max_age, Duration::from_secs(300));
        if cfg.client_id.is_empty() {
            "akit".clone_into(&mut cfg.client_id);
        }
        if cfg.max_response_bytes == 0 {
            cfg.max_response_bytes = 128 << 20;
        }
        if cfg.max_batch_bytes == 0 {
            cfg.max_batch_bytes = 64 << 20;
        }
        let conn = ConnConfig {
            net,
            tls: cfg.tls.clone(),
            server_name: cfg.server_name.clone(),
            client_id: cfg.client_id.clone(),
            sasl: cfg.sasl.clone(),
            dial_timeout: cfg.dial_timeout,
            request_timeout: cfg.request_timeout,
            max_response_bytes: cfg.max_response_bytes,
        };
        Ok(Client {
            cfg,
            conn,
            state: Mutex::new(State::default()),
            slots: Mutex::new(HashMap::new()),
            meta_lock: Mutex::new(()),
            closed: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// The client's settings, the defaults filled in.
    #[must_use]
    pub fn config(&self) -> &Config {
        &self.cfg
    }

    /// Closes every connection; calls in progress fail.
    pub fn close(&self) {
        self.closed
            .store(true, std::sync::atomic::Ordering::Release);
        let slots: Vec<Slot> = lock(&self.slots).drain().map(|(_, s)| s).collect();
        for s in slots {
            if let Some(c) = lock(&s).take() {
                c.close();
            }
        }
    }

    fn slot(&self, addr: &str, fetch: bool) -> Result<Slot, Error> {
        if self.closed.load(std::sync::atomic::Ordering::Acquire) {
            return Err(Error::Other("kafka: client closed".to_owned()));
        }
        Ok(Arc::clone(
            lock(&self.slots)
                .entry((addr.to_owned(), fetch))
                .or_default(),
        ))
    }

    /// The slot's connection, dialled when there is none, it broke or its SASL session ends.
    fn ensure<'a>(
        &self,
        g: &'a mut MutexGuard<'_, Option<BrokerConn>>,
        addr: &str,
        ctx: &Ctx,
    ) -> Result<&'a mut BrokerConn, Error> {
        if g.as_ref().is_some_and(|c| !c.usable()) {
            if let Some(c) = g.take() {
                c.close();
            }
        }
        if g.is_none() {
            **g = Some(BrokerConn::dial(&self.conn, addr, ctx)?);
        }
        g.as_mut().ok_or_else(|| Error::conn(addr, "no connection"))
    }

    /// Runs `f` on a connection to `addr`, which is dropped when `f` fails with a connection's
    /// error.
    fn with_conn<T>(
        &self,
        ctx: &Ctx,
        addr: &str,
        f: impl FnOnce(&mut BrokerConn) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let slot = self.slot(addr, false)?;
        let mut g = lock(&slot);
        let r = f(self.ensure(&mut g, addr, ctx)?);
        if matches!(r, Err(Error::Conn { .. } | Error::Stopped)) {
            if let Some(c) = g.take() {
                c.close();
            }
        }
        r
    }

    /// Asks a broker for the cluster's brokers and the topics' partitions (every topic when none
    /// is named), and keeps what it learns for routing.
    ///
    /// # Errors
    ///
    /// No broker answered.
    pub fn metadata(&self, ctx: &Ctx, topics: &[&str]) -> Result<Metadata, Error> {
        let all = topics.is_empty();
        let names: Vec<String> = topics.iter().map(|t| (*t).to_owned()).collect();
        let m = self.request_metadata(ctx, &names, all)?;
        lock(&self.state).topics.extend(names);
        self.merge(&m, all);
        Ok(m)
    }

    /// One Metadata request to a known broker or a bootstrap one, each tried in turn (in a
    /// random order) until one answers.
    fn request_metadata(&self, ctx: &Ctx, topics: &[String], all: bool) -> Result<Metadata, Error> {
        let mut addrs: Vec<String> = lock(&self.state).brokers.values().cloned().collect();
        shuffle(&mut addrs);
        let mut boot = self.cfg.brokers.clone();
        shuffle(&mut boot);
        addrs.extend(boot);
        let mut last = Error::Other("kafka: no brokers".to_owned());
        for addr in addrs {
            match self.with_conn(ctx, &addr, |bc| self.metadata_on(ctx, bc, topics, all)) {
                Ok(m) => return Ok(m),
                Err(e) => {
                    if ctx.is_done() || !e.retriable() {
                        return Err(e);
                    }
                    last = e;
                }
            }
        }
        Err(last)
    }

    fn metadata_on(
        &self,
        ctx: &Ctx,
        bc: &mut BrokerConn,
        topics: &[String],
        all: bool,
    ) -> Result<Metadata, Error> {
        let v = bc.version(API_METADATA)?;
        let mut e = Encoder::default();
        if all {
            e.int32(-1);
        } else {
            e.int32(i32_of(topics.len()));
            for t in topics {
                e.string(t);
            }
        }
        if v >= 4 {
            e.boolean(self.cfg.allow_auto_topic_creation);
        }
        if v >= 8 {
            e.boolean(false);
            e.boolean(false);
        }
        let resp = bc.round_trip(ctx, after(self.cfg.request_timeout), API_METADATA, v, &e.b)?;
        let mut d = Decoder::new(&resp);
        if v >= 3 {
            d.int32();
        }
        let mut m = Metadata {
            controller_id: -1,
            ..Metadata::default()
        };
        for _ in 0..d.array_len() {
            let node_id = d.int32();
            let host = d.string();
            let port = d.int32();
            let rack = d.nullable_string().unwrap_or_default();
            m.brokers.push(Broker {
                node_id,
                host,
                port,
                rack,
            });
        }
        if v >= 2 {
            m.cluster_id = d.nullable_string().unwrap_or_default();
        }
        m.controller_id = d.int32();
        for _ in 0..d.array_len() {
            let err = code_err(d.int16());
            let name = d.string();
            let internal = d.boolean();
            let mut t = TopicMetadata {
                name,
                err,
                internal,
                partitions: Vec::new(),
            };
            for _ in 0..d.array_len() {
                let err = code_err(d.int16());
                let partition = d.int32();
                let leader = d.int32();
                let leader_epoch = if v >= 7 { d.int32() } else { -1 };
                let replicas = int32s(&mut d);
                let isr = int32s(&mut d);
                let offline = if v >= 5 { int32s(&mut d) } else { Vec::new() };
                t.partitions.push(PartitionMetadata {
                    partition,
                    err,
                    leader,
                    leader_epoch,
                    replicas,
                    isr,
                    offline,
                });
            }
            if v >= 8 {
                d.int32();
            }
            t.partitions.sort_by_key(|p| p.partition);
            m.topics.push(t);
        }
        if v >= 8 {
            d.int32();
        }
        d.check("Metadata").map_err(|e| Error::conn(&bc.addr, e))?;
        Ok(m)
    }

    /// Keeps `m` for routing: its brokers, and its topics over the ones known; a full answer
    /// replaces them.
    fn merge(&self, m: &Metadata, all: bool) {
        let mut s = lock(&self.state);
        s.brokers = m.brokers.iter().map(|b| (b.node_id, b.addr())).collect();
        let mut merged = m.clone();
        if let (Some(old), false) = (&s.meta, all) {
            for t in &old.topics {
                if m.topic(&t.name).is_none() {
                    merged.topics.push(t.clone());
                }
            }
        }
        s.meta = Some(merged);
        s.meta_at = Some(Instant::now());
        s.stale = false;
    }

    fn invalidate(&self) {
        lock(&self.state).stale = true;
    }

    /// Reads the metadata of every topic the client has asked about, `topics` among them,
    /// unless another call has read it since `since`.
    fn refresh(&self, ctx: &Ctx, topics: &[&str], since: Instant) -> Result<(), Error> {
        let _one = lock(&self.meta_lock);
        let names: Vec<String> = {
            let mut s = lock(&self.state);
            s.topics.extend(topics.iter().map(|t| (*t).to_owned()));
            let fresh = s.meta_at.is_some_and(|at| at > since) && !s.stale;
            if fresh {
                if let Some(m) = &s.meta {
                    if topics.iter().all(|t| m.topic(t).is_some()) {
                        return Ok(());
                    }
                }
            }
            s.topics.iter().cloned().collect()
        };
        let m = self.request_metadata(ctx, &names, false)?;
        self.merge(&m, false);
        Ok(())
    }

    /// The address of a partition's leader, the metadata read again when it is stale, old or
    /// lacks the topic.
    fn leader(&self, ctx: &Ctx, topic: &str, partition: i32) -> Result<String, Error> {
        for attempt in 0..2 {
            let now = Instant::now();
            {
                let s = lock(&self.state);
                let ok = !s.stale
                    && s.meta_at
                        .is_some_and(|at| now.duration_since(at) < self.cfg.metadata_max_age);
                let mut t = if ok {
                    s.meta.as_ref().and_then(|m| m.topic(topic))
                } else {
                    None
                };
                if attempt == 0 && t.is_some_and(|t| t.err.is_some()) {
                    t = None; // an error for the topic: ask once more
                }
                if let Some(t) = t {
                    if let Some(e) = &t.err {
                        return Err(e.clone());
                    }
                    let Some(p) = t.partitions.iter().find(|p| p.partition == partition) else {
                        return Err(Error::Code(Code::UNKNOWN_TOPIC_OR_PARTITION));
                    };
                    if p.leader < 0 {
                        return Err(p
                            .err
                            .clone()
                            .unwrap_or(Error::Code(Code::LEADER_NOT_AVAILABLE)));
                    }
                    return s
                        .brokers
                        .get(&p.leader)
                        .cloned()
                        .ok_or(Error::Code(Code::LEADER_NOT_AVAILABLE));
                }
            }
            if attempt > 0 {
                break;
            }
            self.refresh(ctx, &[topic], now)?;
        }
        Err(Error::Code(Code::LEADER_NOT_AVAILABLE))
    }

    /// The number of a topic's partitions, retried while the topic is unknown or leaderless (as
    /// just after it is made).
    ///
    /// # Errors
    ///
    /// The topic's error once the retry time passed, or the pipeline stopping.
    pub fn partitions(&self, ctx: &Ctx, topic: &str) -> Result<i32, Error> {
        self.retry(ctx, || {
            self.leader(ctx, topic, 0)?;
            let s = lock(&self.state);
            Ok(s.meta
                .as_ref()
                .and_then(|m| m.topic(topic))
                .map_or(0, |t| i32_of(t.partitions.len())))
        })
    }

    /// Calls `f` until it succeeds, fails for good, `ctx` ends or the retry time passes, the
    /// metadata read again before each new attempt.
    fn retry<T>(&self, ctx: &Ctx, mut f: impl FnMut() -> Result<T, Error>) -> Result<T, Error> {
        let start = Instant::now();
        let mut backoff = self.cfg.retry_backoff;
        loop {
            let r = f();
            match &r {
                Err(e)
                    if e.retriable()
                        && !ctx.is_done()
                        && start.elapsed().saturating_add(backoff) <= self.cfg.retry_for =>
                {
                    self.invalidate();
                    if !ctx.sleep(backoff) {
                        return r;
                    }
                    backoff = backoff.saturating_mul(2).min(Duration::from_secs(1));
                }
                _ => return r,
            }
        }
    }

    /// Runs a call for `parts`, grouped by their leaders: every leader's request (made by
    /// `build` for the indexes it carries) is written, then each response read and parsed by
    /// `parse`, which returns an error for each index (`None` when done). Parts that fail with an
    /// error that may pass are sent again (the metadata read again when the error says the leader
    /// moved), until they succeed, `ctx` ends or the retry time passes. The errors returned are
    /// the parts' last.
    fn routed(
        &self,
        ctx: &Ctx,
        fetch: bool,
        parts: &[Part],
        build: &mut Build<'_>,
        parse: &mut Parse<'_>,
    ) -> Vec<Option<Error>> {
        let mut errs: Vec<Option<Error>> = vec![None; parts.len()];
        let mut todo: Vec<usize> = (0..parts.len()).collect();
        let start = Instant::now();
        let mut backoff = self.cfg.retry_backoff;
        loop {
            let mut by_addr: BTreeMap<String, Vec<usize>> = BTreeMap::new();
            for &i in &todo {
                let Some((t, p)) = parts.get(i) else {
                    continue;
                };
                match self.leader(ctx, t, *p) {
                    Ok(a) => by_addr.entry(a).or_default().push(i),
                    Err(e) => put(&mut errs, i, Some(e)),
                }
            }
            self.round(ctx, fetch, &by_addr, &mut errs, build, parse);
            let mut again = Vec::new();
            let mut stale = false;
            for &i in &todo {
                if let Some(Some(e)) = errs.get(i) {
                    if e.retriable() {
                        again.push(i);
                        if e.code().is_none_or(Code::stale_metadata) {
                            stale = true;
                        }
                    }
                }
            }
            if again.is_empty()
                || ctx.is_done()
                || start.elapsed().saturating_add(backoff) > self.cfg.retry_for
            {
                return errs;
            }
            if stale {
                self.invalidate();
            }
            if !ctx.sleep(backoff) {
                return errs;
            }
            backoff = backoff.saturating_mul(2).min(Duration::from_secs(1));
            todo = again;
        }
    }

    /// One round of a routed call: the connections of every leader locked in their addresses'
    /// order, each request written, then each response read.
    fn round(
        &self,
        ctx: &Ctx,
        fetch: bool,
        by_addr: &BTreeMap<String, Vec<usize>>,
        errs: &mut [Option<Error>],
        build: &mut Build<'_>,
        parse: &mut Parse<'_>,
    ) {
        let mut slots = Vec::with_capacity(by_addr.len());
        for (addr, idx) in by_addr {
            match self.slot(addr, fetch) {
                Ok(s) => slots.push((addr, idx, s)),
                Err(e) => {
                    for &i in idx {
                        put(errs, i, Some(e.clone()));
                    }
                }
            }
        }
        let mut guards: Vec<_> = slots
            .iter()
            .map(|(addr, idx, s)| (*addr, *idx, lock(s)))
            .collect();
        let set = |errs: &mut [Option<Error>], idx: &[usize], res: Vec<Option<Error>>| {
            for (j, &i) in idx.iter().enumerate() {
                put(errs, i, res.get(j).cloned().flatten());
            }
        };
        // Write every leader's request.
        let mut sent: Vec<Option<(i16, i16, Duration)>> = Vec::with_capacity(guards.len());
        for (addr, idx, g) in &mut guards {
            let r = (|| -> Result<Option<(i16, i16, Duration)>, Error> {
                let bc = self.ensure(g, addr, ctx)?;
                let req = build(bc, idx)?;
                bc.send(req.api, req.version, &req.body, req.expect)?;
                Ok(req.expect.then_some((req.api, req.version, req.wait)))
            })();
            match r {
                Ok(Some(s)) => sent.push(Some(s)),
                Ok(None) => {
                    set(errs, idx, vec![None; idx.len()]);
                    sent.push(None);
                }
                Err(e) => {
                    if matches!(e, Error::Conn { .. } | Error::Stopped) {
                        if let Some(c) = g.take() {
                            c.close();
                        }
                    }
                    set(errs, idx, fill(idx.len(), &e));
                    sent.push(None);
                }
            }
        }
        // Read each response.
        for ((addr, idx, g), s) in guards.iter_mut().zip(sent) {
            let Some((api, version, wait)) = s else {
                continue;
            };
            let Some(bc) = g.as_mut() else { continue };
            let deadline = after(self.cfg.request_timeout.saturating_add(wait));
            match bc.recv(ctx, deadline, api) {
                Ok(resp) => {
                    let res = parse(bc, version, &resp, idx);
                    set(errs, idx, res);
                }
                Err(e) => {
                    if let Some(c) = g.take() {
                        c.close();
                    }
                    let _ = addr;
                    set(errs, idx, fill(idx.len(), &e));
                }
            }
        }
    }

    /// Writes each batch to its partition's leader, the leaders in parallel, and retries a batch
    /// the broker refuses for a reason that may pass or whose connection failed (a retry may
    /// write a batch twice when the first answer was lost). The results are in the batches'
    /// order, at most one batch per partition.
    ///
    /// # Errors
    ///
    /// Two batches for one partition, or a batch that cannot be encoded; the batches' own errors
    /// are in their results.
    pub fn produce(
        &self,
        ctx: &Ctx,
        opts: ProduceOptions,
        batches: &[ProduceBatch],
    ) -> Result<Vec<ProduceResult>, Error> {
        let timeout = if opts.timeout.is_zero() {
            Duration::from_secs(30)
        } else {
            opts.timeout
        };
        let mut parts = Vec::with_capacity(batches.len());
        let mut encoded = Vec::with_capacity(batches.len());
        for b in batches {
            let p = (b.topic.clone(), b.partition);
            if parts.contains(&p) {
                return Err(Error::Other(format!(
                    "kafka: two batches for {}/{} in one produce",
                    b.topic, b.partition
                )));
            }
            parts.push(p);
            let mut buf = Vec::new();
            append_batch(&mut buf, &b.records, opts.compression, opts.level)
                .map_err(|e| Error::Other(format!("kafka: {}/{}: {e}", b.topic, b.partition)))?;
            encoded.push(buf);
        }
        let mut results: Vec<ProduceResult> = (0..batches.len())
            .map(|_| ProduceResult {
                base_offset: -1,
                ..ProduceResult::default()
            })
            .collect();
        let mut build = |bc: &BrokerConn, idx: &[usize]| -> Result<Request, Error> {
            let v = bc.version(API_PRODUCE)?;
            if opts.compression == Compression::Zstd && v < 7 {
                return Err(Error::Msg(
                    format!("kafka: broker {} cannot take zstd (Produce v{v})", bc.addr),
                    Code::UNSUPPORTED_COMPRESSION_TYPE,
                ));
            }
            let mut e = Encoder::default();
            e.int16(-1);
            e.int16(opts.acks.wire());
            e.int32(millis(timeout));
            let topics = by_topic(idx, |i| parts.get(i).map_or("", |p| p.0.as_str()));
            e.int32(i32_of(topics.len()));
            for (t, is) in &topics {
                e.string(t);
                e.int32(i32_of(is.len()));
                for &i in is {
                    e.int32(parts.get(i).map_or(0, |p| p.1));
                    e.bytes(Some(encoded.get(i).map_or(&[][..], Vec::as_slice)));
                }
            }
            Ok(Request {
                api: API_PRODUCE,
                version: v,
                body: e.b,
                expect: opts.acks != Acks::None,
                wait: timeout,
            })
        };
        let mut parse = |bc: &BrokerConn, v: i16, resp: &[u8], idx: &[usize]| {
            let missing = Error::conn(&bc.addr, "Produce: a partition missing from the answer");
            let mut errs = fill(idx.len(), &missing);
            let mut d = Decoder::new(resp);
            for _ in 0..d.array_len() {
                let t = d.string();
                for _ in 0..d.array_len() {
                    let p = d.int32();
                    let code = d.int16();
                    let base = d.int64();
                    let append_time = d.int64();
                    if v >= 5 {
                        d.int64();
                    }
                    let mut msg = None;
                    if v >= 8 {
                        for _ in 0..d.array_len() {
                            d.int32();
                            d.nullable_string();
                        }
                        msg = d.nullable_string();
                    }
                    let Some(j) = idx
                        .iter()
                        .position(|&i| parts.get(i).is_some_and(|x| x.0 == t && x.1 == p))
                    else {
                        continue;
                    };
                    if d.err.is_some() {
                        continue;
                    }
                    if code != 0 {
                        put(
                            &mut errs,
                            j,
                            Some(match msg.filter(|m| !m.is_empty()) {
                                Some(m) => Error::Msg(m, Code(code)),
                                None => Error::Code(Code(code)),
                            }),
                        );
                        continue;
                    }
                    put(&mut errs, j, None);
                    let Some(r) = idx.get(j).and_then(|&i| results.get_mut(i)) else {
                        continue;
                    };
                    r.base_offset = base;
                    r.log_append_time = (append_time >= 0).then_some(append_time);
                }
            }
            if let Err(e) = d.check("Produce") {
                return fill(idx.len(), &Error::conn(&bc.addr, e));
            }
            errs
        };
        let errs = self.routed(ctx, false, &parts, &mut build, &mut parse);
        for (r, e) in results.iter_mut().zip(errs) {
            r.err = e;
        }
        Ok(results)
    }

    /// Reads the partitions from their leaders, the leaders in parallel, each broker waiting up
    /// to `max_wait` for data, and retries partitions whose leader moved or whose connection
    /// failed (without waiting, once another partition has records). Fetches go on connections
    /// of their own, so that a broker's wait holds no produce or metadata request.
    ///
    /// # Errors
    ///
    /// A partition asked twice; the partitions' own errors are in their results.
    pub fn fetch(
        &self,
        ctx: &Ctx,
        mut opts: FetchOptions,
        parts: &[FetchPartition],
    ) -> Result<Vec<FetchResult>, Error> {
        if opts.max_wait.is_zero() {
            opts.max_wait = Duration::from_millis(500);
        }
        if opts.min_bytes <= 0 {
            opts.min_bytes = 1;
        }
        if opts.max_bytes <= 0 {
            opts.max_bytes = 50 << 20;
        }
        if opts.partition_max_bytes <= 0 {
            opts.partition_max_bytes = 1 << 20;
        }
        let mut ps: Vec<Part> = Vec::with_capacity(parts.len());
        for p in parts {
            let k = (p.topic.clone(), p.partition);
            if ps.contains(&k) {
                return Err(Error::Other(format!(
                    "kafka: {}/{} asked twice in one fetch",
                    p.topic, p.partition
                )));
            }
            ps.push(k);
        }
        let mut results: Vec<FetchResult> = parts
            .iter()
            .map(|p| FetchResult {
                next_offset: p.offset,
                high_watermark: -1,
                last_stable_offset: -1,
                log_start_offset: -1,
                ..FetchResult::default()
            })
            .collect();
        let got = std::cell::Cell::new(false);
        let max_batch = self.cfg.max_batch_bytes;
        let mut build = |bc: &BrokerConn, idx: &[usize]| -> Result<Request, Error> {
            let v = bc.version(API_FETCH)?;
            let (wait, min_bytes) = if got.get() {
                (Duration::ZERO, 1)
            } else {
                (opts.max_wait, opts.min_bytes)
            };
            let mut e = Encoder::default();
            e.int32(-1);
            e.int32(millis(wait));
            e.int32(min_bytes);
            e.int32(opts.max_bytes);
            e.int8(i8::from(opts.read_committed));
            if v >= 7 {
                e.int32(0);
                e.int32(-1);
            }
            let topics = by_topic(idx, |i| parts.get(i).map_or("", |p| p.topic.as_str()));
            e.int32(i32_of(topics.len()));
            for (t, is) in &topics {
                e.string(t);
                e.int32(i32_of(is.len()));
                for &i in is {
                    e.int32(parts.get(i).map_or(0, |p| p.partition));
                    if v >= 9 {
                        e.int32(-1);
                    }
                    e.int64(parts.get(i).map_or(0, |p| p.offset));
                    if v >= 5 {
                        e.int64(-1);
                    }
                    e.int32(opts.partition_max_bytes);
                }
            }
            if v >= 7 {
                e.int32(0);
            }
            if v >= 11 {
                e.string("");
            }
            Ok(Request {
                api: API_FETCH,
                version: v,
                body: e.b,
                expect: true,
                wait,
            })
        };
        let mut parse = |bc: &BrokerConn, v: i16, resp: &[u8], idx: &[usize]| {
            let missing = Error::conn(&bc.addr, "Fetch: a partition missing from the answer");
            let mut errs = fill(idx.len(), &missing);
            let mut d = Decoder::new(resp);
            d.int32();
            if v >= 7 {
                let code = d.int16();
                d.int32();
                if d.err.is_none() && code != 0 {
                    return fill(idx.len(), &Error::Code(Code(code)));
                }
            }
            'topics: for _ in 0..d.array_len() {
                let t = d.string();
                for _ in 0..d.array_len() {
                    let p = d.int32();
                    let code = d.int16();
                    let hw = d.int64();
                    let lso = d.int64();
                    let lstart = if v >= 5 { d.int64() } else { -1 };
                    let mut aborted = Vec::new();
                    let n = d.int32();
                    if n > 0 {
                        let n = usize::try_from(n).unwrap_or(usize::MAX);
                        if n > d.remaining() / 16 {
                            d.fail(SHORT);
                        } else {
                            for _ in 0..n {
                                let producer_id = d.int64();
                                let first_offset = d.int64();
                                aborted.push(AbortedTxn {
                                    producer_id,
                                    first_offset,
                                });
                            }
                        }
                    }
                    if v >= 11 {
                        d.int32();
                    }
                    let set = d.bytes().unwrap_or_default();
                    if d.err.is_some() {
                        break 'topics;
                    }
                    let Some(j) = idx.iter().position(|&i| {
                        parts
                            .get(i)
                            .is_some_and(|x| x.topic == t && x.partition == p)
                    }) else {
                        continue;
                    };
                    let Some(&i) = idx.get(j) else {
                        continue;
                    };
                    let Some(r) = results.get_mut(i) else {
                        continue;
                    };
                    r.high_watermark = hw;
                    r.last_stable_offset = lso;
                    r.log_start_offset = lstart;
                    if code != 0 {
                        put(&mut errs, j, Some(Error::Code(Code(code))));
                        continue;
                    }
                    aborted.sort_by_key(|a| a.first_offset);
                    let mut br = BatchReader {
                        max_batch_bytes: max_batch,
                        ..BatchReader::default()
                    };
                    if opts.read_committed {
                        br.aborted = aborted;
                    }
                    let mut recs = Vec::new();
                    match br.read(set, parts.get(i).map_or(0, |p| p.offset), &mut recs) {
                        Ok(next) => {
                            if !recs.is_empty() {
                                got.set(true);
                            }
                            r.records = recs;
                            r.next_offset = next;
                            put(&mut errs, j, None);
                        }
                        Err(e) => put(&mut errs, j, Some(Error::Other(e))),
                    }
                }
            }
            if let Err(e) = d.check("Fetch") {
                return fill(idx.len(), &Error::conn(&bc.addr, e));
            }
            errs
        };
        let errs = self.routed(ctx, true, &ps, &mut build, &mut parse);
        for (r, e) in results.iter_mut().zip(errs) {
            r.err = e;
        }
        Ok(results)
    }

    /// Asks the partitions' leaders for offsets (a time in milliseconds, [`OFFSET_LATEST`] or
    /// [`OFFSET_EARLIEST`] each), the leaders in parallel, retrying as [`produce`](Self::produce)
    /// does: each the offset (-1 when no record is that recent) and its record's time, or its
    /// error.
    ///
    /// # Errors
    ///
    /// A partition asked twice.
    pub fn list_offsets(
        &self,
        ctx: &Ctx,
        read_committed: bool,
        queries: &[(String, i32, i64)],
    ) -> Result<Offsets, Error> {
        let mut ps: Vec<Part> = Vec::with_capacity(queries.len());
        for (t, p, _) in queries {
            let k = (t.clone(), *p);
            if ps.contains(&k) {
                return Err(Error::Other(format!(
                    "kafka: {t}/{p} asked twice in one ListOffsets"
                )));
            }
            ps.push(k);
        }
        let mut found: Vec<(i64, i64)> = vec![(-1, -1); queries.len()];
        let mut build = |bc: &BrokerConn, idx: &[usize]| -> Result<Request, Error> {
            let v = bc.version(API_LIST_OFFSETS)?;
            let mut e = Encoder::default();
            e.int32(-1);
            if v >= 2 {
                e.int8(i8::from(read_committed));
            }
            let topics = by_topic(idx, |i| queries.get(i).map_or("", |q| q.0.as_str()));
            e.int32(i32_of(topics.len()));
            for (t, is) in &topics {
                e.string(t);
                e.int32(i32_of(is.len()));
                for &i in is {
                    e.int32(queries.get(i).map_or(0, |q| q.1));
                    if v >= 4 {
                        e.int32(-1);
                    }
                    e.int64(queries.get(i).map_or(0, |q| q.2));
                }
            }
            Ok(Request {
                api: API_LIST_OFFSETS,
                version: v,
                body: e.b,
                expect: true,
                wait: Duration::ZERO,
            })
        };
        let mut parse = |bc: &BrokerConn, v: i16, resp: &[u8], idx: &[usize]| {
            let missing = Error::conn(&bc.addr, "ListOffsets: a partition missing from the answer");
            let mut errs = fill(idx.len(), &missing);
            let mut d = Decoder::new(resp);
            if v >= 2 {
                d.int32();
            }
            for _ in 0..d.array_len() {
                let t = d.string();
                for _ in 0..d.array_len() {
                    let p = d.int32();
                    let code = d.int16();
                    let ts = d.int64();
                    let off = d.int64();
                    if v >= 4 {
                        d.int32();
                    }
                    let Some(j) = idx
                        .iter()
                        .position(|&i| queries.get(i).is_some_and(|q| q.0 == t && q.1 == p))
                    else {
                        continue;
                    };
                    if d.err.is_some() {
                        continue;
                    }
                    if code != 0 {
                        put(&mut errs, j, Some(Error::Code(Code(code))));
                        continue;
                    }
                    put(&mut errs, j, None);
                    if let Some(f) = idx.get(j).and_then(|&i| found.get_mut(i)) {
                        *f = (off, ts);
                    }
                }
            }
            if let Err(e) = d.check("ListOffsets") {
                return fill(idx.len(), &Error::conn(&bc.addr, e));
            }
            errs
        };
        let errs = self.routed(ctx, false, &ps, &mut build, &mut parse);
        Ok(errs
            .into_iter()
            .zip(found)
            .map(|(e, f)| match e {
                Some(e) => Err(e),
                None => Ok(f),
            })
            .collect())
    }

    /// One partition's offset for `ts` (milliseconds, [`OFFSET_LATEST`] or [`OFFSET_EARLIEST`]),
    /// read uncommitted.
    ///
    /// # Errors
    ///
    /// The partition's error.
    pub fn offset(&self, ctx: &Ctx, topic: &str, partition: i32, ts: i64) -> Result<i64, Error> {
        self.list_offsets(ctx, false, &[(topic.to_owned(), partition, ts)])?
            .pop()
            .unwrap_or(Err(Error::Code(Code::UNKNOWN_SERVER_ERROR)))
            .map(|(o, _)| o)
    }

    /// Creates topics and waits up to `timeout` for their leaders to be chosen. A topic that
    /// exists already is `TOPIC_ALREADY_EXISTS` among the errors, joined.
    ///
    /// # Errors
    ///
    /// The topics' errors, or no broker answering.
    pub fn create_topics(
        &self,
        ctx: &Ctx,
        timeout: Duration,
        topics: &[TopicSpec],
    ) -> Result<(), Error> {
        let mut e = Encoder::default();
        e.int32(i32_of(topics.len()));
        for t in topics {
            e.string(&t.name);
            e.int32(if t.partitions == 0 { -1 } else { t.partitions });
            e.int16(if t.replication_factor == 0 {
                -1
            } else {
                t.replication_factor
            });
            e.int32(0);
            e.int32(i32_of(t.configs.len()));
            for (k, v) in &t.configs {
                e.string(k);
                e.nullable_string(Some(v));
            }
        }
        e.int32(millis(timeout));
        e.boolean(false);
        self.admin(ctx, API_CREATE_TOPICS, &e.b, timeout, true)
    }

    /// Deletes topics, waiting up to `timeout`.
    ///
    /// # Errors
    ///
    /// The topics' errors, or no broker answering.
    pub fn delete_topics(&self, ctx: &Ctx, timeout: Duration, names: &[&str]) -> Result<(), Error> {
        let mut e = Encoder::default();
        e.int32(i32_of(names.len()));
        for n in names {
            e.string(n);
        }
        e.int32(millis(timeout));
        self.admin(ctx, API_DELETE_TOPICS, &e.b, timeout, false)
    }

    /// A topic request to the controller (any broker forwards it, in KRaft), retrying
    /// `NOT_CONTROLLER` and failed connections.
    fn admin(
        &self,
        ctx: &Ctx,
        api: i16,
        body: &[u8],
        timeout: Duration,
        create: bool,
    ) -> Result<(), Error> {
        self.retry(ctx, || {
            let m = self.request_metadata(ctx, &[], false)?;
            self.merge(&m, false);
            let addr = m
                .brokers
                .iter()
                .find(|b| b.node_id == m.controller_id)
                .or_else(|| m.brokers.first())
                .map(Broker::addr)
                .ok_or(Error::Code(Code::LEADER_NOT_AVAILABLE))?;
            let resp = self.with_conn(ctx, &addr, |bc| {
                let v = bc.version(api)?;
                bc.round_trip(
                    ctx,
                    after(self.cfg.request_timeout.saturating_add(timeout)),
                    api,
                    v,
                    body,
                )
            })?;
            let mut d = Decoder::new(&resp);
            d.int32();
            let mut errs = Vec::new();
            for _ in 0..d.array_len() {
                let name = d.string();
                let code = d.int16();
                let msg = if create { d.nullable_string() } else { None };
                if d.err.is_some() || code == 0 {
                    continue;
                }
                if Code(code) == Code::NOT_CONTROLLER {
                    return Err(Error::Code(Code(code)));
                }
                errs.push(match msg.filter(|m| !m.is_empty()) {
                    Some(m) => Error::Msg(format!("kafka: topic {name}: {m}"), Code(code)),
                    None => Error::Msg(format!("kafka: topic {name}"), Code(code)),
                });
            }
            d.check("admin").map_err(|e| Error::conn(&addr, e))?;
            if errs.is_empty() {
                Ok(())
            } else {
                Err(Error::Topics(errs))
            }
        })
    }
}

fn int32s(d: &mut Decoder<'_>) -> Vec<i32> {
    let n = d.array_len();
    (0..n).map(|_| d.int32()).collect()
}

/// Shuffles `v` (which broker is asked first), with the time's nanoseconds as the seed: no
/// security rests on it.
fn shuffle<T>(v: &mut [T]) {
    let mut x = u64::from(akit_sync::Time::now().nanos) | 1;
    for i in (1..v.len()).rev() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let j = usize::try_from(
            x.checked_rem(u64::try_from(i.saturating_add(1)).unwrap_or(1))
                .unwrap_or(0),
        )
        .unwrap_or(0);
        v.swap(i, j);
    }
}
