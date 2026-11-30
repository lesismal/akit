#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's Apache Pulsar (I204, fit's I213: `sync/pulsar`), for Pulsar 2.10 and later: a
//! Pulsar client of akit's own ([`wire`]) on akio's connections; the source `pulsar`, which reads
//! topics, every partition of each, as a reader from the message IDs kept in the pipeline's
//! checkpoint, or through a durable subscription acknowledged cumulatively once every sink has
//! the records, each message made into records by a codec; and the sink `pulsar`, which sends
//! records to topics named from their namespaces, a producer for each partition, a key's records
//! to the partition the Java client's router gives it, batched and compressed, each message
//! carrying an ID made from the record's origin or position, by which a batch written again is
//! not stored twice. Both run on the pipeline's threads and their connections' reader threads,
//! never an I/O thread.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use akit_config::sync::{Codec as CodecConf, PulsarConn, SinkModule, Source as SourceConf};
use akit_sync::{Codec, Ctx, RawCodec, Registry};
use akit_sync_net::{Net, TlsFiles, tls_config};

pub mod sink;
pub mod source;
pub mod wire;

pub use sink::PulsarSink;
pub use source::PulsarSource;

use wire::{
    Client, Compression, Consumer, Error, Message, MessageId, Producer, ProducerMessage,
    SubscribeOptions,
};

/// The client's settings of `c`'s params: the token read from its variable and the TLS files
/// now (fit's `wireConfig`).
///
/// # Errors
///
/// The token's variable unset or empty, or a TLS file that cannot be read.
pub fn config(c: &PulsarConn) -> Result<wire::Config, String> {
    let t = c.timeout();
    let mut cfg = wire::Config {
        url: c.url.clone(),
        server_name: c.server_name.clone(),
        dial_timeout: t,
        request_timeout: t,
        ..wire::Config::default()
    };
    if !c.token_env.is_empty() {
        cfg.token = std::env::var(&c.token_env).unwrap_or_default();
        if cfg.token.is_empty() {
            return Err(format!(
                "token_env: the environment variable {} is not set, or empty",
                c.token_env
            ));
        }
    }
    if c.tls() {
        let files = TlsFiles {
            ca_file: c.ca_file.clone(),
            cert_file: c.cert_file.clone(),
            key_file: c.key_file.clone(),
        };
        cfg.tls = Some(tls_config(&files)?);
    }
    wire::parse_url(&cfg.url).map_err(|e| e.to_string())?;
    Ok(cfg)
}

/// What the connectors ask of Pulsar (fit's `client`): [`wire::Client`], or a fake in the tests.
pub(crate) trait Api: Send + Sync {
    fn partitioned_metadata(&self, ctx: &Ctx, topic: &str) -> Result<u32, Error>;
    fn create_producer(
        &self,
        ctx: &Ctx,
        topic: &str,
        name: &str,
        c: Compression,
    ) -> Result<Box<dyn ProducerApi>, Error>;
    fn subscribe(
        &self,
        ctx: &Ctx,
        topic: &str,
        o: &SubscribeOptions,
    ) -> Result<Arc<dyn ConsumerApi>, Error>;
    fn close(&self);
}

/// A producer (fit's `producer`).
pub(crate) trait ProducerApi: Send {
    fn name(&self) -> &str;
    fn send(&mut self, msgs: &[ProducerMessage]) -> Result<u64, Error>;
    fn receipt(&mut self, ctx: &Ctx, seq: u64) -> Result<MessageId, Error>;
    fn close(&mut self, ctx: &Ctx);
}

/// A consumer (fit's `consumer`).
pub(crate) trait ConsumerApi: Send + Sync {
    fn try_receive(&self) -> Result<Option<Message>, Error>;
    fn receive(&self, ctx: &Ctx, deadline: Option<Instant>) -> Result<Message, Error>;
    fn ack_cumulative(&self, id: &MessageId) -> Result<(), Error>;
    fn last_message_id(&self, ctx: &Ctx) -> Result<MessageId, Error>;
    fn backlog(&self, ctx: &Ctx) -> Result<u64, Error>;
    fn close(&self, ctx: &Ctx);
}

impl Api for Client {
    fn partitioned_metadata(&self, ctx: &Ctx, topic: &str) -> Result<u32, Error> {
        Client::partitioned_metadata(self, ctx, topic)
    }

    fn create_producer(
        &self,
        ctx: &Ctx,
        topic: &str,
        name: &str,
        c: Compression,
    ) -> Result<Box<dyn ProducerApi>, Error> {
        Ok(Box::new(Client::create_producer(
            self, ctx, topic, name, c,
        )?))
    }

    fn subscribe(
        &self,
        ctx: &Ctx,
        topic: &str,
        o: &SubscribeOptions,
    ) -> Result<Arc<dyn ConsumerApi>, Error> {
        Ok(Arc::new(Client::subscribe(self, ctx, topic, o)?))
    }

    fn close(&self) {
        Client::close(self);
    }
}

impl ProducerApi for Producer {
    fn name(&self) -> &str {
        Producer::name(self)
    }

    fn send(&mut self, msgs: &[ProducerMessage]) -> Result<u64, Error> {
        Producer::send(self, msgs)
    }

    fn receipt(&mut self, ctx: &Ctx, seq: u64) -> Result<MessageId, Error> {
        Producer::receipt(self, ctx, seq)
    }

    fn close(&mut self, ctx: &Ctx) {
        let _ = Producer::close(self, ctx);
    }
}

impl ConsumerApi for Consumer {
    fn try_receive(&self) -> Result<Option<Message>, Error> {
        Consumer::try_receive(self)
    }

    fn receive(&self, ctx: &Ctx, deadline: Option<Instant>) -> Result<Message, Error> {
        Consumer::receive(self, ctx, deadline)
    }

    fn ack_cumulative(&self, id: &MessageId) -> Result<(), Error> {
        Consumer::ack_cumulative(self, id)
    }

    fn last_message_id(&self, ctx: &Ctx) -> Result<MessageId, Error> {
        Consumer::last_message_id(self, ctx)
    }

    fn backlog(&self, ctx: &Ctx) -> Result<u64, Error> {
        Consumer::backlog(self, ctx)
    }

    fn close(&self, ctx: &Ctx) {
        let _ = Consumer::close(self, ctx);
    }
}

/// Makes a client (fit's `dialer`).
pub(crate) type Dialer = Arc<dyn Fn() -> Result<Arc<dyn Api>, Error> + Send + Sync>;

/// A client made when first needed, and kept (fit's `holder`).
pub(crate) struct Holder {
    pub(crate) dial: Dialer,
    c: Mutex<Option<Arc<dyn Api>>>,
}

impl Holder {
    pub(crate) fn new(dial: Dialer) -> Holder {
        Holder {
            dial,
            c: Mutex::new(None),
        }
    }

    pub(crate) fn get(&self) -> Result<Arc<dyn Api>, Error> {
        let mut g = self.c.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(c) = &*g {
            return Ok(Arc::clone(c));
        }
        let c = (self.dial)()?;
        *g = Some(Arc::clone(&c));
        Ok(c)
    }

    pub(crate) fn close(&self) {
        let c = self.c.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(c) = c {
            c.close();
        }
    }
}

/// The client closed with the connector: its connections go, and with them what the broker
/// kept for them (producers, consumers, a reader's subscription).
impl Drop for Holder {
    fn drop(&mut self) {
        self.close();
    }
}

/// A dialer of `cfg` on `net`.
fn dialer(cfg: wire::Config, net: Net) -> Dialer {
    Arc::new(move || {
        let c: Arc<dyn Api> = Arc::new(Client::new(cfg.clone(), net.clone())?);
        Ok(c)
    })
}

/// Connects with a client of its own and reads the partitions of each of `topics`, or only
/// connects when there are none (fit's `testTopics`).
pub(crate) fn test_topics(dial: &Dialer, ctx: &Ctx, topics: &[String]) -> Result<(), String> {
    let h = Holder::new(Arc::clone(dial));
    let c = h.get().map_err(|e| e.to_string())?;
    if topics.is_empty() {
        // The connection alone: a lookup of nothing would fail.
        return c
            .partitioned_metadata(ctx, "persistent://public/default/akit-sync-test")
            .map(|_| ())
            .map_err(|e| e.to_string());
    }
    for t in topics {
        c.partitioned_metadata(ctx, t)
            .map_err(|e| format!("pulsar: topic {t}: {e}"))?;
    }
    Ok(())
}

/// The topic a partition of a topic of `n` partitions is read and written as: the topic itself
/// when it is not partitioned.
pub(crate) fn partition_name(topic: &str, n: u32, i: u32) -> String {
    if n == 0 {
        topic.to_owned()
    } else {
        format!("{topic}-partition-{i}")
    }
}

/// The codec a connector's `codec` names: `raw` when it names none.
fn codec(c: Option<&CodecConf>, r: &Registry) -> Result<Arc<dyn Codec>, String> {
    match c {
        None => Ok(Arc::new(RawCodec::default())),
        Some(c) => r.codec_of(Some(c)),
    }
}

/// The source `pulsar` of `c`, its client on `reg`'s engine (or one of its own).
///
/// # Errors
///
/// What the client's settings or the codec refuse.
pub fn source(c: &akit_config::sync::PulsarSource, reg: &Registry) -> Result<PulsarSource, String> {
    let cfg = config(&c.conn)?;
    let net = Net::of(reg)?;
    PulsarSource::new(c.clone(), dialer(cfg, net), codec(c.codec.as_ref(), reg)?)
}

/// The sink `pulsar` of `c`, as [`source`].
///
/// # Errors
///
/// What the client's settings or the codec refuse.
pub fn sink(c: &akit_config::sync::PulsarSink, reg: &Registry) -> Result<PulsarSink, String> {
    let cfg = config(&c.conn)?;
    let net = Net::of(reg)?;
    PulsarSink::new(c.clone(), dialer(cfg, net), codec(c.codec.as_ref(), reg)?)
}

/// Adds the source and the sink `pulsar` to `r`.
#[must_use]
pub fn register(r: Registry) -> Registry {
    let r = r.source_of("pulsar", |s, reg| match s {
        SourceConf::Pulsar(c) => {
            let src: Arc<dyn akit_sync::Source> = Arc::new(source(c, reg)?);
            Ok(src)
        }
        other => Err(format!("pulsar: the source {:?}'s params", other.name())),
    });
    r.sink_of("pulsar", |s, reg| match s {
        SinkModule::Pulsar(c) => {
            let snk: Arc<dyn akit_sync::Sink> = Arc::new(sink(c, reg)?);
            Ok(snk)
        }
        other => Err(format!("pulsar: the sink {:?}'s params", other.name())),
    })
}

#[cfg(test)]
mod fake;
#[cfg(test)]
mod tests;
