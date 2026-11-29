#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The sync role's Redis (I193, fit's I186: `sync/redis`), for Redis 6 and later and Valkey: the
//! source `redis`, which reads streams with `XREAD` from the checkpoint's entry IDs, and the sink
//! `redis`, which adds records to streams with `XADD` or keeps one key per record (`SET`, `HSET`,
//! `DEL`), pipelined. Both speak RESP2 or RESP3 ([`resp`], [`client`]), over TCP or TLS, on a
//! connection of their own on the pipeline's thread, never an I/O thread.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

pub mod client;
mod net;
pub mod resp;
mod sink;
mod source;

pub use net::dialer;
pub use sink::RedisSink;
pub use source::RedisSource;

use akit_config::sync::{REDIS_CLIENT_NAME, RedisConn, SinkModule, Source as SourceConf};
use akit_sync::Registry;

use crate::client::{Conn, Dialer, Options};

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A stream entry's ID, `ms-seq`, as its two numbers (fit's `ParseID`).
#[must_use]
pub fn parse_id(id: &str) -> Option<(u64, u64)> {
    let (a, b) = id.split_once('-')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

/// The options of `c`'s connection: the password read from its environment variable now.
///
/// # Errors
///
/// The variable unset or empty.
pub fn options(c: &RedisConn) -> Result<Options, String> {
    let mut o = Options {
        username: c.username.clone(),
        db: c.db,
        protocol: c.protocol,
        client_name: REDIS_CLIENT_NAME.to_owned(),
        ..Options::default()
    };
    if !c.password_env.is_empty() {
        o.password = std::env::var(&c.password_env).unwrap_or_default();
        if o.password.is_empty() {
            return Err(format!(
                "password_env: the environment variable {} is not set, or empty",
                c.password_env
            ));
        }
    }
    Ok(o)
}

/// The source `redis` of `conf`, its connections made by `dialer`.
///
/// # Errors
///
/// The password's variable unset.
pub fn source(
    conf: akit_config::sync::RedisSource,
    dialer: Box<dyn Dialer>,
) -> Result<RedisSource, String> {
    let o = options(&conf.conn)?;
    Ok(RedisSource::new(conf, Conn::new(dialer, o)))
}

/// The sink `redis` of `conf`, its connections made by `dialer`.
///
/// # Errors
///
/// The password's variable unset.
pub fn sink(
    conf: akit_config::sync::RedisSink,
    dialer: Box<dyn Dialer>,
) -> Result<RedisSink, String> {
    let o = options(&conf.conn)?;
    Ok(RedisSink::new(conf, Conn::new(dialer, o)))
}

/// Makes the dialer of a connector's connection, of its params and the registry (whose engine
/// the network's dialer uses).
pub type NewDialer =
    Arc<dyn Fn(&RedisConn, &Registry) -> Result<Box<dyn Dialer>, String> + Send + Sync>;

/// Adds the source and the sink `redis` to `r`, their connections made by `dialer`'s dialers.
#[must_use]
pub fn register_with(r: Registry, dialer: &NewDialer) -> Registry {
    let d = Arc::clone(dialer);
    let r = r.source_of("redis", move |s, reg| match s {
        SourceConf::Redis(c) => {
            let src: Arc<dyn akit_sync::Source> = Arc::new(source(c.clone(), d(&c.conn, reg)?)?);
            Ok(src)
        }
        other => Err(format!("redis: the source {:?}'s params", other.name())),
    });
    let d = Arc::clone(dialer);
    r.sink_of("redis", move |s, reg| match s {
        SinkModule::Redis(c) => {
            let snk: Arc<dyn akit_sync::Sink> = Arc::new(sink(c.clone(), d(&c.conn, reg)?)?);
            Ok(snk)
        }
        other => Err(format!("redis: the sink {:?}'s params", other.name())),
    })
}

/// Adds the source and the sink `redis` to `r`, their connections on the role's network.
#[must_use]
pub fn register(r: Registry) -> Registry {
    let d: NewDialer = Arc::new(dialer);
    register_with(r, &d)
}

#[cfg(test)]
mod fake;
#[cfg(test)]
mod tests;
