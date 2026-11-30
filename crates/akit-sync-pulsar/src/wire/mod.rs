//! A client of Apache Pulsar's binary protocol of akit's own (I204, fit's I213:
//! `sync/pulsar/wire`), for Pulsar 2.10 and later, with no driver: connections over TCP or TLS
//! on akio's (`akit-sync-net`), authenticated with a token; topics looked up, redirects followed
//! across brokers and proxies; partitioned topics' metadata; producers that send batches
//! compressed with LZ4, zlib, zstd or snappy and wait for the broker's receipts; and consumers,
//! of a durable subscription or a reader's, that read batches with flow permits and acknowledge
//! cumulatively. Its protobuf commands are encoded by hand. Each connection has a reader thread
//! of its own, never an I/O thread; frames, queues and decompression are bounded.

pub mod client;
pub mod commands;
pub(crate) mod conn;
pub mod errors;
pub mod frame;
pub(crate) mod proto;

pub use client::{
    CLIENT_VERSION, Client, Config, Consumer, DEFAULT_KEEP_ALIVE, DEFAULT_MAX_DECOMPRESSED,
    DEFAULT_RECEIVER_QUEUE, DEFAULT_TIMEOUT, Producer, SubscribeOptions, parse_url,
};
pub use commands::{EARLIEST_ID, InitialPosition, KeyValue, LATEST_ID, MessageId, SubType};
pub use conn::Notify;
pub use errors::{Error, Kind, code, server_error_name};
pub use frame::{Compression, Message, ProducerMessage, key_string};

#[cfg(test)]
pub(crate) mod fake;
#[cfg(test)]
mod tests;
