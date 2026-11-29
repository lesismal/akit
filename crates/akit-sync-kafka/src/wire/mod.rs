//! A Kafka client of akit's own (I191, fit's I184: `sync/kafka/wire`), with no driver: the
//! protocol's APIs for metadata, produce, fetch, list offsets and API versions (and creating and
//! deleting topics, for tools and tests), record batches of magic 2, SASL PLAIN and SCRAM, and
//! TLS, on akio's connections (`akit-sync-net`), never an I/O thread.
//!
//! The client follows partitions' leaders: a request a broker refuses because it no longer
//! leads the partition (or a connection that fails) reads the metadata again and goes to the
//! new leader, until the call's `Ctx` ends or its retry time has passed. It is not a consumer
//! group and not idempotent: offsets are the caller's to keep (sync keeps them in its
//! checkpoint), and a produce retried after its answer was lost writes its records again, so
//! delivery is at least once.

pub mod batch;
pub mod client;
pub mod compress;
pub(crate) mod conn;
pub(crate) mod encoding;
pub mod errors;
pub mod partition;
pub mod sasl;

pub use batch::{Header, KRecord};
pub use client::{
    Acks, Broker, Client, Config, FetchOptions, FetchPartition, FetchResult, Metadata,
    OFFSET_EARLIEST, OFFSET_LATEST, PartitionMetadata, ProduceBatch, ProduceOptions, ProduceResult,
    TopicMetadata, TopicSpec,
};
pub use compress::Compression;
pub use errors::{Code, Error};
pub use partition::{murmur2, partition_for};
pub use sasl::{SASL_PLAIN, SASL_SCRAM_SHA256, SASL_SCRAM_SHA512, Sasl};

#[cfg(test)]
pub(crate) mod fake;
#[cfg(test)]
mod tests;
