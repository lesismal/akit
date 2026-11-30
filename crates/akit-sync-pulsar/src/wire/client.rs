//! The client (fit's `client.go`): connections by broker, dialled when a call first needs them
//! and again once they break; topics looked up, redirects followed and proxies gone through;
//! partitioned topics' metadata; producers that send batches and wait for their receipts; and
//! consumers, of a durable subscription or a reader's, that read with flow permits and
//! acknowledge cumulatively.
//!
//! It does not reconnect what a lost connection served (fit's decision 6 of I213): the producers
//! and consumers on it fail, and their callers (the pipeline's retry) make them again.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use akit_sync::Ctx;
use akit_sync_net::{Net, TlsFiles, tls_config};

use super::commands::{
    InitialPosition, LOOKUP_CONNECT, MessageId, SubType, SubscribeCmd, ack_cmd, close_consumer_cmd,
    close_producer_cmd, consumer_stats_cmd, flow_cmd, get_last_message_id_cmd, lookup_cmd,
    partitioned_metadata_cmd, producer_cmd, send_cmd, subscribe_cmd,
};
use super::conn::{
    Conn, ConnConfig, ConsumerState, Ended, Notify, ProducerState, after, lock, stopped, wait_for,
};
use super::errors::{Error, Kind};
use super::frame::{
    Compression, Message, Metadata, ProducerMessage, build_batch, compress, frame, payload_frame,
};

/// The default bound of connecting and of each answer.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
/// The default keep-alive.
pub const DEFAULT_KEEP_ALIVE: Duration = Duration::from_secs(30);
/// The default bound of a message's bytes once decompressed.
pub const DEFAULT_MAX_DECOMPRESSED: usize = 64 << 20;
/// The default receive queue of a consumer.
pub const DEFAULT_RECEIVER_QUEUE: usize = 1000;
/// The default version the brokers see.
pub const CLIENT_VERSION: &str = "akit-sync";
const MAX_REDIRECTS: usize = 20;

/// A client's settings (fit's `Config`); [`Client::new`] fills the zero values.
#[derive(Clone, Default)]
pub struct Config {
    /// The service URL: `pulsar://host:port`, or `pulsar+ssl://host:port` for TLS, several hosts
    /// separated by commas, tried in order.
    pub url: String,
    /// TLS's configuration for `pulsar+ssl://`: the system's roots when `None`.
    pub tls: Option<akio::tls::ClientConfig>,
    /// The name the brokers' certificates must have: each broker's host when empty.
    pub server_name: String,
    /// When set, authenticates with the token method.
    pub token: String,
    /// Connecting: [`DEFAULT_TIMEOUT`] when zero.
    pub dial_timeout: Duration,
    /// Each answer and each write: [`DEFAULT_TIMEOUT`] when zero.
    pub request_timeout: Duration,
    /// How often the brokers are pinged; a connection with nothing from its broker for two of
    /// them is closed. [`DEFAULT_KEEP_ALIVE`] when zero.
    pub keep_alive: Duration,
    /// The version the brokers see: [`CLIENT_VERSION`] when empty.
    pub client_version: String,
    /// A message's bytes once decompressed: [`DEFAULT_MAX_DECOMPRESSED`] when 0.
    pub max_decompressed: usize,
}

impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Config")
            .field("url", &self.url)
            .field("tls", &self.tls.is_some())
            .field("server_name", &self.server_name)
            .field("token", &!self.token.is_empty())
            .field("request_timeout", &self.request_timeout)
            .finish_non_exhaustive()
    }
}

/// Splits `h` as Go's `net.SplitHostPort` does.
fn split_host_port(h: &str) -> Option<(&str, &str)> {
    if let Some(r) = h.strip_prefix('[') {
        let (host, port) = r.split_once("]:")?;
        if host.contains(']') || port.contains(':') {
            return None;
        }
        return Some((host, port));
    }
    let (host, port) = h.split_once(':')?;
    if port.contains(':') {
        return None;
    }
    Some((host, port))
}

/// A service URL's hosts, and whether it is TLS.
///
/// # Errors
///
/// A URL that is not `pulsar://` or `pulsar+ssl://` of hosts and ports.
pub fn parse_url(u: &str) -> Result<(Vec<String>, bool), Error> {
    let (rest, tls) = if let Some(r) = u.strip_prefix("pulsar://") {
        (r, false)
    } else if let Some(r) = u.strip_prefix("pulsar+ssl://") {
        (r, true)
    } else {
        return Err(Error::other(format!(
            "pulsar: {u:?} is not a pulsar:// or pulsar+ssl:// URL"
        )));
    };
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    let mut hosts = Vec::new();
    for h in rest.split(',') {
        let h = if split_host_port(h).is_some() {
            h.to_owned()
        } else {
            let port = if tls { "6651" } else { "6650" };
            if h.contains(':') {
                format!("[{h}]:{port}")
            } else {
                format!("{h}:{port}")
            }
        };
        let host = split_host_port(&h).map_or("", |(host, _)| host);
        if host.is_empty() || h.contains(['/', '?', '#', '@', ' ']) {
            return Err(Error::other(format!(
                "pulsar: {h:?} in {u:?} is not a host and port"
            )));
        }
        hosts.push(h);
    }
    Ok((hosts, tls))
}

struct Inner {
    cfg: Arc<ConnConfig>,
    hosts: Vec<String>,
    tls: bool,
    /// The client's own context: its connections' I/O runs under it, and it ends with the
    /// client.
    io: Ctx,
    notify: Arc<Notify>,
    ids: AtomicU64,
    reqs: AtomicU64,
    conns: Mutex<HashMap<String, Arc<Conn>>>,
    closed: AtomicBool,
}

impl Inner {
    fn close(&self) {
        self.closed.store(true, Ordering::Release);
        let conns = std::mem::take(&mut *lock(&self.conns));
        for c in conns.values() {
            c.fail(&Error::closed(""));
        }
    }

    fn req(&self) -> u64 {
        self.reqs.fetch_add(1, Ordering::Relaxed).wrapping_add(1)
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.close();
        self.io.cancel();
    }
}

/// A Pulsar client: its connections, by broker. It may be used by several threads at once.
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("hosts", &self.inner.hosts)
            .field("tls", &self.inner.tls)
            .finish_non_exhaustive()
    }
}

impl Client {
    /// A client of `cfg`, its connections dialled by `net`'s engine; nothing is dialled until a
    /// call needs it.
    ///
    /// # Errors
    ///
    /// A URL that does not parse, or the system's roots that cannot be read for TLS.
    pub fn new(cfg: Config, net: Net) -> Result<Client, Error> {
        let (hosts, tls) = parse_url(&cfg.url)?;
        let or = |d: Duration, def: Duration| if d.is_zero() { def } else { d };
        let tls_cfg = match (tls, cfg.tls) {
            (false, _) => None,
            (true, Some(t)) => Some(t),
            (true, None) => Some(tls_config(&TlsFiles::default()).map_err(Error::other)?),
        };
        let cc = ConnConfig {
            net,
            tls: tls_cfg,
            server_name: cfg.server_name,
            token: cfg.token,
            client_version: if cfg.client_version.is_empty() {
                CLIENT_VERSION.to_owned()
            } else {
                cfg.client_version
            },
            dial_timeout: or(cfg.dial_timeout, DEFAULT_TIMEOUT),
            request_timeout: or(cfg.request_timeout, DEFAULT_TIMEOUT),
            keep_alive: or(cfg.keep_alive, DEFAULT_KEEP_ALIVE),
            max_decompressed: if cfg.max_decompressed == 0 {
                DEFAULT_MAX_DECOMPRESSED
            } else {
                cfg.max_decompressed
            },
        };
        Ok(Client {
            inner: Arc::new(Inner {
                cfg: Arc::new(cc),
                hosts,
                tls,
                io: Ctx::new(),
                notify: Notify::new(),
                ids: AtomicU64::new(0),
                reqs: AtomicU64::new(0),
                conns: Mutex::new(HashMap::new()),
                closed: AtomicBool::new(false),
            }),
        })
    }

    /// Closes every connection, failing what waits on them; later calls fail.
    pub fn close(&self) {
        self.inner.close();
    }

    /// The open connection to `addr` (through it to `proxy_to` when set), dialled when there is
    /// none.
    fn conn(&self, ctx: &Ctx, addr: &str, proxy_to: &str) -> Result<Arc<Conn>, Error> {
        let key = format!("{addr}|{proxy_to}");
        let i = &self.inner;
        let mut conns = lock(&i.conns);
        if i.closed.load(Ordering::Acquire) {
            return Err(Error::closed(""));
        }
        if let Some(c) = conns.get(&key) {
            if c.failure().is_none() {
                return Ok(Arc::clone(c));
            }
        }
        let c = Conn::dial(&i.cfg, addr, proxy_to, ctx, &i.io, &i.notify)?;
        conns.insert(key, Arc::clone(&c));
        Ok(c)
    }

    /// A connection to the service URL's first host that answers.
    fn service_conn(&self, ctx: &Ctx) -> Result<(Arc<Conn>, String), Error> {
        let mut last = Error::other("pulsar: no hosts");
        for h in &self.inner.hosts {
            match self.conn(ctx, h, "") {
                Ok(c) => return Ok((c, h.clone())),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    /// How many partitions `topic` has: 0 for a topic that is not partitioned.
    ///
    /// # Errors
    ///
    /// No host answering, or the broker's error.
    pub fn partitioned_metadata(&self, ctx: &Ctx, topic: &str) -> Result<u32, Error> {
        let (c, _) = self.service_conn(ctx)?;
        let r = c.request(
            ctx,
            self.inner.req(),
            &format!("the partitions of {topic}"),
            |req| partitioned_metadata_cmd(topic, req),
        )?;
        Ok(r.partitions)
    }

    /// The broker that serves `topic`, redirects followed, and a connection to it.
    fn lookup(&self, ctx: &Ctx, topic: &str) -> Result<Arc<Conn>, Error> {
        let (mut c, service) = self.service_conn(ctx)?;
        let mut authoritative = false;
        for _ in 0..MAX_REDIRECTS {
            let r = c.request(
                ctx,
                self.inner.req(),
                &format!("lookup of {topic}"),
                |req| lookup_cmd(topic, req, authoritative),
            )?;
            let url = if self.inner.tls {
                &r.broker_url_tls
            } else {
                &r.broker_url
            };
            let (hosts, _) = parse_url(url)
                .map_err(|e| Error::other(format!("pulsar: lookup of {topic}: the broker {e}")))?;
            let host = hosts.first().cloned().unwrap_or_default();
            c = if r.proxy {
                self.conn(ctx, &service, &host)?
            } else {
                self.conn(ctx, &host, "")?
            };
            if r.lookup_type == LOOKUP_CONNECT {
                return Ok(c);
            }
            authoritative = r.authoritative;
        }
        Err(Error::other(format!(
            "pulsar: lookup of {topic}: more than {MAX_REDIRECTS} redirects"
        )))
    }

    /// A producer of `topic` named `name` (the broker names it when empty), compressing with
    /// `compression`. With deduplication on, a producer of a name the topic had carries on from
    /// the last sequence ID the broker stored of it.
    ///
    /// # Errors
    ///
    /// The lookup, or the broker's refusal.
    pub fn create_producer(
        &self,
        ctx: &Ctx,
        topic: &str,
        name: &str,
        compression: Compression,
    ) -> Result<Producer, Error> {
        let c = self.lookup(ctx, topic)?;
        let id = self
            .inner
            .ids
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1);
        c.add(|st| {
            st.producers.insert(
                id,
                ProducerState {
                    topic: topic.to_owned(),
                    ..ProducerState::default()
                },
            );
        })?;
        let mut p = Producer {
            inner: Arc::clone(&self.inner),
            c,
            id,
            topic: topic.to_owned(),
            name: String::new(),
            last_seq: -1,
            compression,
            next: 0,
        };
        let r = p.c.request(
            ctx,
            self.inner.req(),
            &format!("the producer of {topic}"),
            |req| producer_cmd(topic, id, req, name),
        )?;
        p.name = r.producer_name;
        p.last_seq = r.last_sequence_id;
        p.next = u64::try_from(p.last_seq.saturating_add(1).max(0)).unwrap_or(0);
        Ok(p)
    }

    /// A consumer of `topic`, its flow permits given.
    ///
    /// # Errors
    ///
    /// The lookup, or the broker's refusal.
    pub fn subscribe(
        &self,
        ctx: &Ctx,
        topic: &str,
        o: &SubscribeOptions,
    ) -> Result<Consumer, Error> {
        let c = self.lookup(ctx, topic)?;
        let queue_size = if o.receiver_queue == 0 {
            DEFAULT_RECEIVER_QUEUE
        } else {
            o.receiver_queue
        };
        let id = self
            .inner
            .ids
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1);
        c.add(|st| {
            st.consumers.insert(
                id,
                ConsumerState {
                    topic: topic.to_owned(),
                    queue: std::collections::VecDeque::new(),
                    queue_size,
                    taken: 0,
                    err: None,
                    ended: false,
                    notify: o.notify.clone(),
                },
            );
        })?;
        let cs = Consumer {
            inner: Arc::clone(&self.inner),
            c,
            id,
            topic: topic.to_owned(),
            queue_size,
        };
        let mut so = SubscribeCmd {
            topic,
            subscription: &o.subscription,
            consumer_name: &o.consumer_name,
            sub_type: o.sub_type,
            consumer: id,
            req: 0,
            durable: o.durable,
            start: o.start,
            initial: o.initial,
        };
        cs.c.request(
            ctx,
            self.inner.req(),
            &format!("subscribe to {topic}"),
            |req| {
                so.req = req;
                subscribe_cmd(&so)
            },
        )?;
        cs.c.write(frame(&flow_cmd(id, queue_size)))?;
        Ok(cs)
    }
}

/// A producer of a topic, or a partition of one.
pub struct Producer {
    inner: Arc<Inner>,
    c: Arc<Conn>,
    id: u64,
    topic: String,
    name: String,
    last_seq: i64,
    compression: Compression,
    next: u64,
}

impl std::fmt::Debug for Producer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Producer")
            .field("topic", &self.topic)
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

impl Drop for Producer {
    fn drop(&mut self) {
        lock(&self.c.st).producers.remove(&self.id);
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

impl Producer {
    /// The producer's name, as the broker has it.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The last sequence ID the broker stored of the producer's name when it was made, -1 for
    /// none (or deduplication off).
    #[must_use]
    pub fn last_sequence_id(&self) -> i64 {
        self.last_seq
    }

    /// The most bytes the broker takes in one message, or batch.
    #[must_use]
    pub fn max_message_size(&self) -> usize {
        lock(&self.c.st).max_message
    }

    /// Sends `msgs` as one batch, and returns its first sequence ID, which
    /// [`receipt`](Producer::receipt) waits for. Several sends may be in flight.
    ///
    /// # Errors
    ///
    /// No messages, a batch larger than the broker takes ([`Kind::TooLarge`]), or the producer
    /// or its connection failed.
    pub fn send(&mut self, msgs: &[ProducerMessage]) -> Result<u64, Error> {
        if msgs.is_empty() {
            return Err(Error::other("pulsar: no messages to send"));
        }
        {
            let st = lock(&self.c.st);
            if let Some(e) = st
                .producers
                .get(&self.id)
                .map_or_else(|| Some(Error::closed("")), |p| p.err.clone())
            {
                return Err(e);
            }
        }
        let seq = self.next;
        let n = msgs.len();
        let n64 = u64::try_from(n).unwrap_or(u64::MAX);
        let highest = seq.wrapping_add(n64).wrapping_sub(1);
        let payload = build_batch(msgs, seq);
        let meta = Metadata {
            producer_name: self.name.clone(),
            sequence_id: seq,
            publish_time: now_ms(),
            compression: self.compression,
            uncompressed_size: u32::try_from(payload.len()).unwrap_or(u32::MAX),
            num_messages: i32::try_from(n).unwrap_or(i32::MAX),
            highest_sequence_id: highest,
            ..Metadata::default()
        };
        let data = compress(self.compression, &payload);
        let m = meta.encode();
        let max = self.max_message_size();
        let size = m.len().saturating_add(data.len());
        if size > max {
            return Err(Error::new(
                Kind::TooLarge,
                format!(
                    "pulsar: larger than the broker's max message size: {size} bytes of {n} messages, past {max}"
                ),
            ));
        }
        {
            let mut st = lock(&self.c.st);
            let Some(p) = st.producers.get_mut(&self.id) else {
                return Err(Error::closed(""));
            };
            if let Some(e) = &p.err {
                return Err(e.clone());
            }
            p.sends.insert(seq, None);
        }
        self.next = self.next.wrapping_add(n64);
        let f = payload_frame(&send_cmd(self.id, seq, n, highest), &m, &data);
        if let Err(e) = self.c.write(f) {
            if let Some(p) = lock(&self.c.st).producers.get_mut(&self.id) {
                p.sends.remove(&seq);
            }
            return Err(e);
        }
        Ok(seq)
    }

    /// Waits for the broker's receipt of the send whose first sequence ID is `seq`, within the
    /// request timeout: the ID of the entry it stored.
    ///
    /// # Errors
    ///
    /// The broker's error, the producer or its connection failed, no receipt in time, or `ctx`
    /// done.
    pub fn receipt(&self, ctx: &Ctx, seq: u64) -> Result<MessageId, Error> {
        let res = wait_for(
            &self.c.notify,
            ctx,
            after(self.c.cfg.request_timeout),
            || {
                let mut st = lock(&self.c.st);
                let Some(p) = st.producers.get_mut(&self.id) else {
                    return Some(Err(Error::closed("")));
                };
                match p.sends.get(&seq) {
                    None => Some(Err(Error::other(format!(
                        "pulsar: no send {seq} in flight"
                    )))),
                    Some(None) => None,
                    Some(Some(_)) => p.sends.remove(&seq).flatten(),
                }
            },
        );
        match res {
            Ok(r) => r,
            Err(Ended::Stopped) => Err(stopped()),
            Err(Ended::Timeout) => {
                let e = Error::new(
                    Kind::Timeout,
                    format!(
                        "pulsar: send to {}: no receipt within {:?}",
                        self.topic, self.c.cfg.request_timeout
                    ),
                );
                if let Some(p) = lock(&self.c.st).producers.get_mut(&self.id) {
                    p.fail(&e);
                }
                Err(e)
            }
        }
    }

    /// Closes the producer.
    ///
    /// # Errors
    ///
    /// The broker's error, or no answer in time.
    pub fn close(&mut self, ctx: &Ctx) -> Result<(), Error> {
        let res = if self.c.failure().is_some() {
            Ok(())
        } else {
            self.c
                .request(
                    ctx,
                    self.inner.req(),
                    &format!("close the producer of {}", self.topic),
                    |req| close_producer_cmd(self.id, req),
                )
                .map(|_| ())
        };
        if let Some(p) = lock(&self.c.st).producers.get_mut(&self.id) {
            p.fail(&Error::closed(""));
        }
        res
    }
}

/// A consumer's settings.
#[derive(Debug, Clone, Default)]
pub struct SubscribeOptions {
    /// The subscription's name.
    pub subscription: String,
    /// Its type.
    pub sub_type: SubType,
    /// A subscription the broker keeps, acknowledged; a reader's is not durable, and starts at
    /// `start`.
    pub durable: bool,
    /// Where a reader starts: after the message it names, or at [`EARLIEST_ID`] or
    /// [`LATEST_ID`]; `None` leaves it to `initial`.
    ///
    /// [`EARLIEST_ID`]: super::EARLIEST_ID
    /// [`LATEST_ID`]: super::LATEST_ID
    pub start: Option<MessageId>,
    /// Where a durable subscription made now starts.
    pub initial: InitialPosition,
    /// The consumer's name, the broker's when empty.
    pub consumer_name: String,
    /// How many messages the broker may send ahead of what is received:
    /// [`DEFAULT_RECEIVER_QUEUE`] when 0.
    pub receiver_queue: usize,
    /// Bumped, besides the client's, when a message arrives or the consumer fails, so that one
    /// thread can wait on several consumers.
    pub notify: Option<Arc<Notify>>,
}

/// A consumer of a topic, or a partition of one.
pub struct Consumer {
    inner: Arc<Inner>,
    c: Arc<Conn>,
    id: u64,
    topic: String,
    queue_size: usize,
}

impl std::fmt::Debug for Consumer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Consumer")
            .field("topic", &self.topic)
            .finish_non_exhaustive()
    }
}

impl Drop for Consumer {
    fn drop(&mut self) {
        lock(&self.c.st).consumers.remove(&self.id);
    }
}

impl Consumer {
    /// The topic, or partition, it reads.
    #[must_use]
    pub fn topic(&self) -> &str {
        &self.topic
    }

    /// The next message received, `None` when there is none yet; the permits taken are given
    /// back at half the queue.
    ///
    /// # Errors
    ///
    /// Once the consumer has failed and its messages are taken; [`Kind::EndOfTopic`] at a
    /// terminated topic's end.
    pub fn try_receive(&self) -> Result<Option<Message>, Error> {
        let mut st = lock(&self.c.st);
        let Some(cs) = st.consumers.get_mut(&self.id) else {
            return Err(Error::closed(""));
        };
        let Some(m) = cs.queue.pop_front() else {
            if let Some(e) = &cs.err {
                return Err(e.clone());
            }
            if cs.ended {
                return Err(Error::new(
                    Kind::EndOfTopic,
                    "pulsar: the topic was terminated and is read to its end",
                ));
            }
            return Ok(None);
        };
        cs.taken = cs.taken.saturating_add(1);
        let mut permits = 0;
        if cs.taken >= (self.queue_size / 2).max(1) {
            permits = cs.taken;
            cs.taken = 0;
        }
        drop(st);
        if permits > 0 {
            // A failure fails the next call, with the connection.
            let _ = self.c.write(frame(&flow_cmd(self.id, permits)));
        }
        Ok(Some(m))
    }

    /// Waits for the next message, until `deadline` (the request timeout when `None`).
    ///
    /// # Errors
    ///
    /// [`try_receive`](Consumer::try_receive)'s, the time passed, or `ctx` done.
    pub fn receive(
        &self,
        ctx: &Ctx,
        deadline: Option<std::time::Instant>,
    ) -> Result<Message, Error> {
        let deadline = deadline.unwrap_or_else(|| after(self.c.cfg.request_timeout));
        match wait_for(&self.c.notify, ctx, deadline, || {
            self.try_receive().transpose()
        }) {
            Ok(r) => r,
            Err(Ended::Stopped) => Err(stopped()),
            Err(Ended::Timeout) => Err(Error::new(
                Kind::Timeout,
                format!("pulsar: {}: no message in time", self.topic),
            )),
        }
    }

    /// Acknowledges `id` and every message before it. It does not wait: the connection's
    /// reader sends it, or the connection's next write, before its own frame.
    ///
    /// # Errors
    ///
    /// The connection or the consumer closed.
    pub fn ack_cumulative(&self, id: &MessageId) -> Result<(), Error> {
        match lock(&self.c.st).consumers.get(&self.id) {
            None => return Err(Error::closed("")),
            Some(cs) => {
                if let Some(e) = &cs.err {
                    return Err(e.clone());
                }
            }
        }
        self.c.queue(frame(&ack_cmd(self.id, id)))
    }

    /// The ID of the topic's last message; its entry is -1 when the topic has none.
    ///
    /// # Errors
    ///
    /// The broker's error, or the connection's.
    pub fn last_message_id(&self, ctx: &Ctx) -> Result<MessageId, Error> {
        let r = self.c.request(
            ctx,
            self.inner.req(),
            &format!("the last message of {}", self.topic),
            |req| get_last_message_id_cmd(self.id, req),
        )?;
        Ok(r.message_id)
    }

    /// How many messages the subscription has not acknowledged: its backlog.
    ///
    /// # Errors
    ///
    /// The broker's error, or the connection's.
    pub fn backlog(&self, ctx: &Ctx) -> Result<u64, Error> {
        let r = self.c.request(
            ctx,
            self.inner.req(),
            &format!("the stats of {}", self.topic),
            |req| consumer_stats_cmd(self.id, req),
        )?;
        Ok(r.backlog)
    }

    /// Closes the consumer; a reader's subscription goes with it. The acknowledgements queued
    /// before it reach the broker first: the close is written after them.
    ///
    /// # Errors
    ///
    /// The broker's error, or no answer in time.
    pub fn close(&self, ctx: &Ctx) -> Result<(), Error> {
        let res = if self.c.failure().is_some() {
            Ok(())
        } else {
            self.c
                .request(
                    ctx,
                    self.inner.req(),
                    &format!("close the consumer of {}", self.topic),
                    |req| close_consumer_cmd(self.id, req),
                )
                .map(|_| ())
        };
        if let Some(cs) = lock(&self.c.st).consumers.get_mut(&self.id) {
            cs.fail(&Error::closed(""));
        }
        res
    }
}

#[cfg(test)]
impl Client {
    pub(crate) fn conns_for_test(&self) -> Vec<Arc<Conn>> {
        lock(&self.inner.conns).values().cloned().collect()
    }
}

#[cfg(test)]
impl Consumer {
    pub(crate) fn id(&self) -> u64 {
        self.id
    }

    pub(crate) fn err(&self) -> Option<Error> {
        lock(&self.c.st)
            .consumers
            .get(&self.id)
            .and_then(|c| c.err.clone())
    }
}
