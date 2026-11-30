//! A client of AMQP 0-9-1, RabbitMQ's protocol (fit's `sync/rabbitmq/wire`): a connection dialled
//! over TCP or TLS to the first of a cluster's nodes that answers, authenticated with PLAIN or
//! EXTERNAL (a client certificate), with heartbeats, the broker's flow control
//! (`connection.blocked` and `channel.flow`) and one channel, on which it consumes with a prefetch
//! and acknowledges, and publishes with publisher confirms. Frames are bounded by the `frame_max`
//! agreed and messages by [`Config::max_body`]. The connection is driven by the thread that owns
//! it; a ticker thread of its own sends its heartbeats.

pub mod codec;
pub mod conn;

pub use codec::{FieldValue, Properties, Table};
pub use conn::{
    CODE_ACCESS_REFUSED, CODE_NOT_FOUND, CODE_PRECONDITION_FAILED, Config, Conn, DEFAULT_FRAME_MAX,
    DEFAULT_HEARTBEAT, DEFAULT_MAX_BODY, DEFAULT_TIMEOUT, Delivery, Error, QueueInfo, Return,
    Waker,
};

#[cfg(test)]
pub(crate) mod fake;
#[cfg(test)]
mod tests;
