//! An MQTT client of akit's own (I205, fit's I214: `sync/mqtt/wire`), of versions 3.1.1 and 5,
//! with no driver: TLS, a user and password, keep-alive, persistent sessions, QoS 0, 1 and 2
//! both ways, topic filters, MQTT 5's properties (user properties, message expiry, topic aliases
//! both ways, content types, reason codes and strings, subscription identifiers), UNSUBSCRIBE,
//! will messages, and MQTT 5's enhanced authentication (AUTH, re-authentication too) with SCRAM
//! (SHA-1, SHA-256, SHA-512), on akio's connections (`akit-sync-net`), never an I/O thread.
//!
//! A [`Client`] is one connection, used by one thread at a time, which reads the server's
//! packets as it waits ([`Client::poll`]); a thread of the connection's own keeps it alive.
//! Messages the server sends are acknowledged only when the caller says so, in the order they
//! came. Publishes are bounded in flight; packets are bounded in size both ways. A connection
//! lost is an error, never retried here.

pub mod client;
pub mod packet;
pub mod scram;
pub mod topic;

pub use client::{
    Client, Config, DEFAULT_MAX_INFLIGHT, DEFAULT_MAX_PACKET_SIZE, DEFAULT_RECEIVE_MAXIMUM,
    DEFAULT_TIMEOUT, Message, Subscription, VERSION_5, VERSION_311, Will,
};
pub use packet::{
    ConnectError, Error, MAX_REMAINING, MAX_SUBSCRIPTION_ID, ReasonError, UserProperty,
};
pub use scram::{
    AuthExchange, Authenticator, SCRAM_SHA1, SCRAM_SHA256, SCRAM_SHA512, Scram, Started, scram,
};
pub use topic::{match_topic, valid_topic_filter, valid_topic_name};

#[cfg(test)]
pub(crate) mod fake;
#[cfg(test)]
mod tests;
