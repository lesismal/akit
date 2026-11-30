#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's RabbitMQ (I202, fit's I211: `sync/rabbitmq`), for RabbitMQ 3.13 and 4.x: the
//! source `rabbitmq`, which consumes queues (classic and quorum) with a prefetch and acknowledges
//! each delivery only once every sink has its records, and stream queues from offsets kept in the
//! pipeline's checkpoint; and the sink `rabbitmq`, which publishes records to an exchange,
//! persistent, a batch held until the broker confirms all of it. Both speak AMQP 0-9-1 through
//! [`wire`], on connections of their own on the role's engine, driven by the pipeline's threads.

use std::sync::{Arc, OnceLock};

use akit_config::sync::{
    Codec as CodecConf, RABBITMQ_CONNECTION_NAME, RabbitConn, SinkModule, Source as SourceConf,
};
use akit_sync::{Codec, Field, RawCodec, Registry, Time, Value};
use akit_sync_net::{Net, TlsFiles, tls_config};

pub mod sink;
pub mod source;
pub mod wire;

pub use sink::RabbitSink;
pub use source::RabbitSource;

use wire::{FieldValue, Table};

/// The header a record's key is in, which the sink writes and the source reads (fit's, so that
/// fit's and akit's pipelines read each other's messages).
pub const KEY_HEADER: &str = "fit-key";
/// The header of a record's operation.
pub const OP_HEADER: &str = "fit-op";
/// The header of a record's namespace.
pub const NAMESPACE_HEADER: &str = "fit-namespace";

/// The wire's config of `c`: the password read from its variable and the TLS files now.
///
/// # Errors
///
/// The password's variable unset or empty, or a TLS file that cannot be read.
pub fn wire_config(c: &RabbitConn) -> Result<wire::Config, String> {
    let mut cfg = wire::Config {
        addrs: c.addresses.clone(),
        vhost: c.vhost.clone(),
        username: c.username.clone(),
        external: c.external,
        server_name: c.server_name.clone(),
        timeout: c.timeout(),
        heartbeat: Some(c.heartbeat()),
        frame_max: u32::try_from(c.frame_max()).unwrap_or(u32::MAX),
        max_body: c.max_message_bytes(),
        name: RABBITMQ_CONNECTION_NAME.to_owned(),
        ..wire::Config::default()
    };
    if !c.external {
        cfg.password = std::env::var(&c.password_env).unwrap_or_default();
        if cfg.password.is_empty() {
            return Err(format!(
                "password_env: the environment variable {} is not set, or empty",
                c.password_env
            ));
        }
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

/// A field table's value as a record's (fit's `value`).
#[must_use]
pub fn value(v: &FieldValue) -> Value {
    match v {
        FieldValue::Void => Value::Null,
        FieldValue::Bool(b) => Value::Bool(*b),
        FieldValue::I8(n) => Value::Int(i64::from(*n)),
        FieldValue::U8(n) => Value::Int(i64::from(*n)),
        FieldValue::I16(n) => Value::Int(i64::from(*n)),
        FieldValue::U16(n) => Value::Int(i64::from(*n)),
        FieldValue::I32(n) => Value::Int(i64::from(*n)),
        FieldValue::U32(n) => Value::Int(i64::from(*n)),
        FieldValue::I64(n) => Value::Int(*n),
        FieldValue::F32(f) => Value::Float(f64::from(*f)),
        FieldValue::F64(f) => Value::Float(*f),
        FieldValue::Decimal { scale, value } => Value::Decimal(decimal(*scale, *value)),
        FieldValue::Str(s) => Value::String(s.clone()),
        FieldValue::Bytes(b) => Value::Bytes(b.clone()),
        FieldValue::Timestamp(t) => Value::Time(Time::utc(*t, 0)),
        FieldValue::Table(t) => table(t),
        FieldValue::Array(a) => Value::Array(a.iter().map(value).collect()),
    }
}

/// A field table as a map, its fields in name order (fit's `table`).
#[must_use]
pub fn table(t: &Table) -> Value {
    Value::Map(t.iter().map(|(k, v)| Field::new(k, value(v))).collect())
}

/// A field table's decimal as text (fit's `decimal`).
fn decimal(scale: u8, v: i32) -> String {
    let digits = format!(
        "{:0width$}",
        v.unsigned_abs(),
        width = usize::from(scale).saturating_add(1)
    );
    let mut s = String::new();
    if v < 0 {
        s.push('-');
    }
    if scale > 0 {
        let cut = digits.len().saturating_sub(usize::from(scale));
        s.push_str(digits.get(..cut).unwrap_or_default());
        s.push('.');
        s.push_str(digits.get(cut..).unwrap_or_default());
    } else {
        s.push_str(&digits);
    }
    s
}

/// The source `rabbitmq` of `c`.
///
/// # Errors
///
/// What the wire's config or the codec refuses.
pub fn source(c: &akit_config::sync::RabbitSource, reg: &Registry) -> Result<RabbitSource, String> {
    Ok(RabbitSource::new(
        c.clone(),
        wire_config(&c.conn)?,
        Engine::of(reg),
        codec(c.codec.as_ref(), reg)?,
    ))
}

/// The sink `rabbitmq` of `c`.
///
/// # Errors
///
/// What the wire's config or the codec refuses.
pub fn sink(c: &akit_config::sync::RabbitSink, reg: &Registry) -> Result<RabbitSink, String> {
    Ok(RabbitSink::new(
        c.clone(),
        wire_config(&c.conn)?,
        Engine::of(reg),
        codec(c.codec.as_ref(), reg)?,
    ))
}

/// Adds the source and the sink `rabbitmq` to `r`.
#[must_use]
pub fn register(r: Registry) -> Registry {
    let r = r.source_of("rabbitmq", |s, reg| match s {
        SourceConf::Rabbitmq(c) => {
            let src: Arc<dyn akit_sync::Source> = Arc::new(source(c, reg)?);
            Ok(src)
        }
        other => Err(format!("rabbitmq: the source {:?}'s params", other.name())),
    });
    r.sink_of("rabbitmq", |s, reg| match s {
        SinkModule::Rabbitmq(c) => {
            let snk: Arc<dyn akit_sync::Sink> = Arc::new(sink(c, reg)?);
            Ok(snk)
        }
        other => Err(format!("rabbitmq: the sink {:?}'s params", other.name())),
    })
}

#[cfg(test)]
mod tests;
