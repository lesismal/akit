#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's Kafka (I191 and I192, fit's I184 and I185: `sync/kafka`), for Kafka 3.x and
//! later and Redpanda: a Kafka client of akit's own ([`wire`]) on akio's connections; the source
//! `kafka`, which reads topics' partitions from offsets kept in the pipeline's checkpoint (no
//! consumer group), each message made into records by a codec; and the sink `kafka`, which
//! produces records to topics named from their namespaces, keyed by the records' keys, batched and
//! compressed, acknowledged by every in-sync replica by default. Both run on the pipeline's
//! threads, never an I/O thread.

use std::sync::Arc;

use akit_config::sync::{Codec as CodecConf, KafkaConn, SinkModule, Source as SourceConf};
use akit_sync::{Codec, RawCodec, Registry};
use akit_sync_net::{Net, TlsFiles, tls_config};

pub mod sink;
pub mod source;
pub mod wire;

pub use sink::KafkaSink;
pub use source::KafkaSource;

/// The client of `c`'s params on `net`: the SASL password read from its variable and the TLS
/// files now.
///
/// # Errors
///
/// The password's variable unset, a TLS file that cannot be read, or params the client refuses.
pub fn client(c: &KafkaConn, net: Net) -> Result<wire::Client, String> {
    let t = c.timeout();
    let mut cfg = wire::Config {
        brokers: c.brokers.clone(),
        client_id: c.client_id().to_owned(),
        server_name: c.server_name.clone(),
        dial_timeout: t,
        request_timeout: t,
        retry_for: t,
        ..wire::Config::default()
    };
    if !c.sasl.is_empty() {
        let password = std::env::var(&c.password_env).unwrap_or_default();
        if password.is_empty() {
            return Err(format!(
                "password_env: the environment variable {} is not set, or empty",
                c.password_env
            ));
        }
        cfg.sasl = Some(wire::Sasl {
            mechanism: c.sasl.clone(),
            username: c.username.clone(),
            password,
        });
    }
    if c.tls {
        let files = TlsFiles {
            ca_file: c.ca_file.clone(),
            cert_file: c.cert_file.clone(),
            key_file: c.key_file.clone(),
        };
        cfg.tls = Some(tls_config(&files)?);
    }
    wire::Client::new(cfg, net).map_err(|e| e.to_string())
}

/// The codec a connector's `codec` names: `raw` when it names none.
fn codec(c: Option<&CodecConf>, r: &Registry) -> Result<Arc<dyn Codec>, String> {
    match c {
        None => Ok(Arc::new(RawCodec::default())),
        Some(c) => r.codec_of(Some(c)),
    }
}

/// The source `kafka` of `c`, its client on `reg`'s engine (or one of its own).
///
/// # Errors
///
/// What the client or the codec refuses.
pub fn source(c: &akit_config::sync::KafkaSource, reg: &Registry) -> Result<KafkaSource, String> {
    let cl = client(&c.conn, Net::of(reg)?)?;
    Ok(KafkaSource::new(
        c.clone(),
        Arc::new(cl),
        codec(c.codec.as_ref(), reg)?,
    ))
}

/// The source `kafka` of `c` reading its messages with `codec`, not the one `c` names: for a
/// source built on this one that picks the codec itself (the `tidb` source, I192b; fit's
/// `SetCodec`).
///
/// # Errors
///
/// What the client refuses.
pub fn source_with_codec(
    c: &akit_config::sync::KafkaSource,
    reg: &Registry,
    codec: Arc<dyn Codec>,
) -> Result<KafkaSource, String> {
    let cl = client(&c.conn, Net::of(reg)?)?;
    Ok(KafkaSource::new(c.clone(), Arc::new(cl), codec))
}

/// The sink `kafka` of `c`, as [`source`].
///
/// # Errors
///
/// A compression akit cannot write yet, or what the client or the codec refuses.
pub fn sink(c: &akit_config::sync::KafkaSink, reg: &Registry) -> Result<KafkaSink, String> {
    let opts = sink::produce_options(c)?;
    let cl = client(&c.conn, Net::of(reg)?)?;
    Ok(KafkaSink::new(
        c.clone(),
        Arc::new(cl),
        codec(c.codec.as_ref(), reg)?,
        opts,
    ))
}

/// Adds the source and the sink `kafka` to `r`.
#[must_use]
pub fn register(r: Registry) -> Registry {
    let r = r.source_of("kafka", |s, reg| match s {
        SourceConf::Kafka(c) => {
            let src: Arc<dyn akit_sync::Source> = Arc::new(source(c, reg)?);
            Ok(src)
        }
        other => Err(format!("kafka: the source {:?}'s params", other.name())),
    });
    r.sink_of("kafka", |s, reg| match s {
        SinkModule::Kafka(c) => {
            let snk: Arc<dyn akit_sync::Sink> = Arc::new(sink(c, reg)?);
            Ok(snk)
        }
        other => Err(format!("kafka: the sink {:?}'s params", other.name())),
    })
}

#[cfg(test)]
mod tests;
