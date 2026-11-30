//! A client of NATS, the text protocol of nats-server 2.x, and of JetStream's API over it (fit's
//! `sync/nats/wire`).

pub mod conn;
pub mod js;
pub mod nkeys;

pub use conn::{
    Client, Config, DEFAULT_DIAL_TIMEOUT, DEFAULT_MAX_HELD, DEFAULT_PING_INTERVAL,
    DEFAULT_RECONNECT_WAIT, Error, Event, Header, Info, MAX_LINE, Msg, Waker, header_get,
    valid_subject,
};
pub use js::{
    API_PREFIX, ConsumerConfig, ConsumerInfo, ERR_CONSUMER_NOT_FOUND, ERR_STREAM_NOT_FOUND,
    FetchRequest, Meta, PubAck, SequencePair, StreamConfig, StreamInfo, StreamState, parse_meta,
};
pub use nkeys::{KeyPair, parse_creds, seed_of};

#[cfg(test)]
pub(crate) mod fake;
#[cfg(test)]
mod tests;
