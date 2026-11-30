//! The sync role's MongoDB (fit's `sync/mongo`): [`wire`], a client of BSON and `OP_MSG` (I188);
//! [`source`], the source `mongo`, change streams after a snapshot by `_id` (I189); [`sink`], the
//! sink `mongo`, bulk upserts and deletes by `_id` (I190); [`conn`], the connection params they
//! share (I190b). [`register`] adds the source and the sink to a registry.

use std::sync::Arc;

use akit_config::sync::{SinkModule, Source as SourceConf};
use akit_sync::{Registry, Sink, Source};

pub mod conn;
pub mod sink;
pub mod source;
pub mod wire;

/// The modules' name.
pub const NAME: &str = "mongo";

/// Adds the source and the sink `mongo` to `r`.
#[must_use]
pub fn register(r: Registry) -> Registry {
    r.source_of(NAME, |s, reg| match s {
        SourceConf::Mongo(c) => Ok(Arc::new(source::MongoSource::new(reg, c)?) as Arc<dyn Source>),
        other => Err(format!("{:?} is not the mongo source", other.name())),
    })
    .sink_of(NAME, |s, reg| match s {
        SinkModule::Mongo(c) => Ok(Arc::new(sink::MongoSink::new(reg, c)?) as Arc<dyn Sink>),
        other => Err(format!("{:?} is not the mongo sink", other.name())),
    })
}

#[cfg(test)]
mod sink_tests;
