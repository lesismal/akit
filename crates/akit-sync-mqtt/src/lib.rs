#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's MQTT (I205, fit's I214: `sync/mqtt`), of versions 3.1.1 and 5, for EMQX,
//! Mosquitto and any other broker: an MQTT client of akit's own ([`wire`]) on akio's
//! connections; the source `mqtt`, which subscribes to topic filters in a persistent session of
//! its client ID and acknowledges each message of QoS 1 and 2 (PUBACK, PUBREC) only once every
//! sink has its records, so that the broker sends again, on the next connection, what a pipeline
//! stopped or killed had not written; and the sink `mqtt`, which publishes records to topics made
//! of a template, at a QoS, retained or not, with the publishes in flight bounded. Both run on
//! the pipeline's threads, never an I/O thread.

use std::sync::Arc;

use akit_config::sync::{MqttConn, SinkModule, Source as SourceConf};
use akit_sync::{Codec, Ctx, Registry};
use akit_sync_net::{Net, TlsFiles, tls_config};

pub mod sink;
pub mod source;
pub mod wire;

pub use sink::MqttSink;
pub use source::MqttSource;

use wire::{Client, Error, Message, UserProperty, VERSION_5, VERSION_311, Will};

/// The client's config of `c`'s params: the password read from its variable and the TLS files
/// now (fit's `wireConfig`, what needs the environment or a file).
///
/// # Errors
///
/// The password's variable unset or empty, a TLS file that cannot be read, or SCRAM without a
/// user name.
pub fn wire_config(c: &MqttConn) -> Result<wire::Config, String> {
    let mut cfg = wire::Config {
        client_id: c.client_id.clone(),
        version: if c.v311 { VERSION_311 } else { VERSION_5 },
        username: c.username.clone(),
        server_name: c.server_name.clone(),
        timeout: c.timeout(),
        keep_alive: c.keep_alive(),
        max_packet_size: c.max_packet_size(),
        ..wire::Config::default()
    };
    if !c.password_env.is_empty() {
        cfg.password = env(&c.password_env).unwrap_or_default();
        if cfg.password.is_empty() {
            return Err(format!(
                "password_env: the environment variable {} is not set, or empty",
                c.password_env
            ));
        }
    }
    if !c.auth_method.is_empty() {
        let a = wire::scram(&c.auth_method, &c.username, &cfg.password)
            .map_err(|e| format!("auth_method: {e}"))?;
        if cfg.password.is_empty() {
            return Err(format!(
                "auth_method: {} needs a username and password_env",
                c.auth_method
            ));
        }
        // The password proves itself in the exchange: CONNECT does not carry it.
        cfg.auth = Some(Arc::new(a));
        cfg.password.clear();
    }
    if let Some(w) = &c.will {
        cfg.will = Some(Will {
            message: Message {
                topic: w.topic.clone(),
                payload: w.payload.as_bytes().to_vec(),
                qos: w.qos,
                retain: w.retain,
                message_expiry: w.message_expiry,
                content_type: w.content_type.clone(),
                user_properties: user_properties(&w.user_properties),
                ..Message::default()
            },
            delay: w.delay,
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
    Ok(cfg)
}

/// The environment variable `name`; the tests' own in the tests (Rust's `set_var` is
/// `unsafe`, which akit forbids).
fn env(name: &str) -> Option<String> {
    #[cfg(test)]
    {
        tests::env(name)
    }
    #[cfg(not(test))]
    {
        std::env::var(name).ok()
    }
}

/// `props` as MQTT 5's user properties, in the order of their names.
pub(crate) fn user_properties(
    props: &std::collections::BTreeMap<String, String>,
) -> Vec<UserProperty> {
    props
        .iter()
        .map(|(k, v)| UserProperty::new(k.clone(), v.clone()))
        .collect()
}

/// Connects to the first of `servers` that takes the connection (fit's `connect`); `ctx` done
/// tries no other.
pub(crate) fn connect(
    net: &Net,
    cfg: &wire::Config,
    servers: &[String],
    ctx: &Ctx,
) -> Result<Client, Error> {
    let mut errs: Vec<Error> = Vec::new();
    for s in servers {
        let mut c = cfg.clone();
        s.clone_into(&mut c.address);
        match Client::dial(net, c, ctx) {
            Ok(c) => return Ok(c),
            Err(e) => errs.push(e),
        }
        if ctx.is_done() {
            break;
        }
    }
    if errs.len() == 1 {
        if let Some(e) = errs.pop() {
            return Err(e);
        }
    }
    if errs.is_empty() {
        return Err(Error::Conn("mqtt: no servers".to_owned()));
    }
    Err(Error::Conn(
        errs.iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    ))
}

/// `n` random bytes in hex.
pub(crate) fn random_hex(n: usize) -> String {
    let mut b = vec![0u8; n];
    if akio_crypto::rand::fill_random(&mut b).is_err() {
        // No randomness: the time's nanoseconds, enough to keep two IDs apart.
        let t = akit_sync::Time::now();
        b = t.nanos.to_be_bytes().to_vec();
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// A client ID of a connection `test` makes, its own so that it does not take a running
/// pipeline's session over.
pub(crate) fn test_id(id: &str) -> String {
    let id = if id.is_empty() { "akit" } else { id };
    format!("{id}-test-{}", random_hex(6))
}

/// Whether a publish's error is one sending it again cannot cure.
pub(crate) fn permanent(e: &Error) -> bool {
    match e {
        Error::PacketTooLarge(_) | Error::NotSupported(_) => true,
        Error::Reason(r) => matches!(r.code, 0x87 | 0x90 | 0x95 | 0x99 | 0x9A | 0x9B),
        _ => false,
    }
}

/// The codec a connector's `codec` names: none, the connectors' own form, when it names none.
fn codec(
    c: Option<&akit_config::sync::Codec>,
    r: &Registry,
) -> Result<Option<Arc<dyn Codec>>, String> {
    match c {
        None => Ok(None),
        Some(c) => r.codec_of(Some(c)).map(Some),
    }
}

/// The source `mqtt` of `c`, its connections on `reg`'s engine (or one of its own).
///
/// # Errors
///
/// What the params' environment or files, or the codec, refuse.
pub fn source(c: &akit_config::sync::MqttSource, reg: &Registry) -> Result<MqttSource, String> {
    let cfg = wire_config(&c.conn)?;
    Ok(MqttSource::new(
        c.clone(),
        cfg,
        Net::of(reg)?,
        codec(c.codec.as_ref(), reg)?,
    ))
}

/// The sink `mqtt` of `c`, as [`source`].
///
/// # Errors
///
/// What the params' environment or files, or the codec, refuse.
pub fn sink(c: &akit_config::sync::MqttSink, reg: &Registry) -> Result<MqttSink, String> {
    let cfg = wire_config(&c.conn)?;
    Ok(MqttSink::new(
        c.clone(),
        cfg,
        Net::of(reg)?,
        codec(c.codec.as_ref(), reg)?,
    ))
}

/// Adds the source and the sink `mqtt` to `r`.
#[must_use]
pub fn register(r: Registry) -> Registry {
    let r = r.source_of("mqtt", |s, reg| match s {
        SourceConf::Mqtt(c) => {
            let src: Arc<dyn akit_sync::Source> = Arc::new(source(c, reg)?);
            Ok(src)
        }
        other => Err(format!("mqtt: the source {:?}'s params", other.name())),
    });
    r.sink_of("mqtt", |s, reg| match s {
        SinkModule::Mqtt(c) => {
            let snk: Arc<dyn akit_sync::Sink> = Arc::new(sink(c, reg)?);
            Ok(snk)
        }
        other => Err(format!("mqtt: the sink {:?}'s params", other.name())),
    })
}

#[cfg(test)]
mod tests;
