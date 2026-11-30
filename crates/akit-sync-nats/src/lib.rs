#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's NATS (I203, fit's I212: `sync/nats`), for nats-server 2.10 and later: the
//! source `nats`, which reads a JetStream stream through a durable pull consumer, acknowledging
//! each message once every sink has it, the stream sequence in the pipeline's checkpoint so that
//! a consumer lost is made again where the checkpoint is; or core NATS subjects, at most once;
//! and the sink `nats`, which publishes records to JetStream with a `Nats-Msg-Id` from their
//! origins or positions, so that the stream's duplicate window drops a batch sent again, or to
//! core NATS. Both speak the protocol through [`wire`], on connections of their own on the
//! role's engine, driven by the pipeline's threads.

use std::sync::{Arc, OnceLock};

use akit_config::sync::{Codec as CodecConf, JsonForm, NatsConn, SinkModule, Source as SourceConf};
use akit_sync::{Codec, JsonCodec, RawCodec, Record, Registry, Value};
use akit_sync_net::{Net, TlsFiles, tls_config};

pub mod sink;
pub mod source;
pub mod wire;

pub use sink::NatsSink;
pub use source::NatsSource;

/// The header a record's key is in, which the sink writes and the source reads (fit's, so that
/// fit's and akit's pipelines read each other's messages).
pub const KEY_HEADER: &str = "Fit-Key";
/// The header of a record's operation.
pub const OP_HEADER: &str = "Fit-Op";
/// The header of a record's namespace.
pub const NAMESPACE_HEADER: &str = "Fit-Namespace";
/// The header JetStream's duplicate window reads.
pub const MSG_ID_HEADER: &str = "Nats-Msg-Id";

/// The wire's config of `c`: the token and password read from their variables, the NKey,
/// creds and TLS files read now (fit's `wireConfig`).
///
/// # Errors
///
/// A variable unset or empty, or a file that cannot be read or holds no key.
pub fn wire_config(c: &NatsConn) -> Result<wire::Config, String> {
    let mut cfg = wire::Config {
        servers: c.servers.clone(),
        name: c.name().to_owned(),
        dial_timeout: c.timeout(),
        server_name: c.server_name.clone(),
        ..wire::Config::default()
    };
    let env = |field: &str, name: &str| -> Result<String, String> {
        match std::env::var(name) {
            Ok(v) if !v.is_empty() => Ok(v),
            _ => Err(format!(
                "{field}: the environment variable {name} is not set, or empty"
            )),
        }
    };
    if !c.token_env.is_empty() {
        cfg.token = env("token_env", &c.token_env)?;
    }
    if !c.username.is_empty() {
        cfg.user = c.username.clone();
        cfg.password = env("password_env", &c.password_env)?;
    }
    if !c.nkey_file.is_empty() {
        let b = std::fs::read_to_string(&c.nkey_file)
            .map_err(|e| format!("nkey_file: {}: {e}", c.nkey_file))?;
        cfg.nkey = Some(
            wire::KeyPair::parse_seed(&b)
                .map_err(|e| format!("nkey_file: {}: {e}", c.nkey_file))?,
        );
    }
    if !c.creds_file.is_empty() {
        let b = std::fs::read_to_string(&c.creds_file)
            .map_err(|e| format!("creds_file: {}: {e}", c.creds_file))?;
        let (jwt, seed) = wire::parse_creds(&b).map_err(|e| format!("creds_file: {e}"))?;
        cfg.jwt = jwt;
        cfg.nkey = Some(wire::KeyPair::parse_seed(&seed).map_err(|e| format!("creds_file: {e}"))?);
    }
    if c.tls {
        cfg.tls = Some(tls_config(&TlsFiles {
            ca_file: c.ca_file.clone(),
            cert_file: c.cert_file.clone(),
            key_file: c.key_file.clone(),
        })?);
    }
    Ok(cfg)
}

/// The engine of a module's connections: the role's, or one of its own made at the first dial
/// (so that loading the module, as `akit validate` does, starts none).
#[derive(Clone)]
pub struct Engine {
    registry: Registry,
    net: Arc<OnceLock<Net>>,
}

impl Engine {
    /// The engine of `registry`.
    #[must_use]
    pub fn of(registry: &Registry) -> Engine {
        Engine {
            registry: registry.clone(),
            net: Arc::new(OnceLock::new()),
        }
    }

    /// The engine, made now if it was not.
    ///
    /// # Errors
    ///
    /// An engine of its own that cannot start.
    pub fn net(&self) -> Result<&Net, String> {
        if let Some(n) = self.net.get() {
            return Ok(n);
        }
        let n = Net::of(&self.registry)?;
        Ok(self.net.get_or_init(|| n))
    }
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Engine")
    }
}

/// The codec a connector's `codec` names: `raw` when it names none.
fn codec(c: Option<&CodecConf>, r: &Registry) -> Result<Arc<dyn Codec>, String> {
    match c {
        None => Ok(Arc::new(RawCodec::default())),
        Some(c) => r.codec_of(Some(c)),
    }
}

/// A record's key as the key header has it (fit's `keyText`, RabbitMQ's `fit-key`'s): strings
/// and bytes as they are, anything else as plain JSON; `None` without a key.
#[must_use]
pub fn key_text(r: &Record) -> Option<String> {
    match &r.key {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        Value::Bytes(b) => Some(String::from_utf8_lossy(b).into_owned()),
        k => {
            let mut row = Record::default();
            row.after = k.clone();
            let mut b = Vec::new();
            // A key's values all encode.
            let _ = JsonCodec::new(JsonForm::Plain).encode(&mut b, &[Arc::new(row)]);
            if b.last() == Some(&b'\n') {
                b.pop();
            }
            Some(String::from_utf8_lossy(&b).into_owned())
        }
    }
}

/// The source `nats` of `c`.
///
/// # Errors
///
/// What the wire's config or the codec refuses.
pub fn source(c: &akit_config::sync::NatsSource, reg: &Registry) -> Result<NatsSource, String> {
    Ok(NatsSource::new(
        c.clone(),
        wire_config(&c.conn)?,
        Engine::of(reg),
        codec(c.codec.as_ref(), reg)?,
    ))
}

/// The sink `nats` of `c`.
///
/// # Errors
///
/// What the wire's config or the codec refuses.
pub fn sink(c: &akit_config::sync::NatsSink, reg: &Registry) -> Result<NatsSink, String> {
    Ok(NatsSink::new(
        c.clone(),
        wire_config(&c.conn)?,
        Engine::of(reg),
        codec(c.codec.as_ref(), reg)?,
    ))
}

/// Adds the source and the sink `nats` to `r`.
#[must_use]
pub fn register(r: Registry) -> Registry {
    let r = r.source_of("nats", |s, reg| match s {
        SourceConf::Nats(c) => {
            let src: Arc<dyn akit_sync::Source> = Arc::new(source(c, reg)?);
            Ok(src)
        }
        other => Err(format!("nats: the source {:?}'s params", other.name())),
    });
    r.sink_of("nats", |s, reg| match s {
        SinkModule::Nats(c) => {
            let snk: Arc<dyn akit_sync::Sink> = Arc::new(sink(c, reg)?);
            Ok(snk)
        }
        other => Err(format!("nats: the sink {:?}'s params", other.name())),
    })
}

#[cfg(test)]
mod tests;
