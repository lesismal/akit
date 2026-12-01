//! The interoperability and recovery matrix (I199, fit's I192 and the second round's sources of
//! fit's I222): each source against one fixed set of sinks. For each source, a table (or
//! collection, topic, queue, stream) is filled, a pipeline of the source into every sink at once
//! is started, a mixed load of inserts, updates, deletes, key changes and transactions of several
//! changes is written to the source while the pipeline is killed at random crash points again and
//! again, and at the end every sink must hold what the source holds, row for row.
//!
//! The sinks are PostgreSQL, MySQL, MongoDB, Elasticsearch, ClickHouse and Redis (keys), one
//! server each. The sources are those of `sources.rs`: PostgreSQL, MySQL, MongoDB, TiDB through
//! TiCDC, Debezium's events in Kafka, RabbitMQ, NATS JetStream, Pulsar and MQTT (Mosquitto and
//! EMQX), SQL Server through CDC, and Doris polled by a cursor.
//! `AKIT_SYNC_MATRIX_SOURCES` (families separated by commas or spaces) picks some, every one when
//! unset; `AKIT_SYNC_MATRIX=full` runs a larger load with more kills. `tests/sync/matrix.sh`
//! starts one server of each kind and runs it. Without the sinks' servers the test says why and
//! passes, unless `AKIT_SYNC_INTEROP=required`. Every wait is bounded (rule 31).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    missing_docs,
    dead_code
)]

#[path = "matrix/configs.rs"]
mod configs;
#[path = "matrix/model.rs"]
mod model;
#[path = "matrix/runner.rs"]
mod runner;
#[path = "matrix/servers.rs"]
mod servers;
#[path = "matrix/sinks.rs"]
mod sinks;
#[path = "matrix/sources.rs"]
mod sources;

use std::sync::Arc;

use runner::{run_source, size};
use servers::{Sinks, required};

/// Every source of the environment against the sinks, in parallel.
#[test]
fn matrix() {
    let sinks = match Sinks::from_env() {
        Ok(s) => s,
        Err(e) => {
            assert!(!required(), "{e}");
            eprintln!("matrix: skipped, {e} (tests/sync/matrix.sh sets them)");
            return;
        }
    };
    let (sources, none) = sources::sources();
    for n in &none {
        eprintln!("matrix: {n}");
    }
    if required() {
        assert!(none.is_empty(), "sources missing: {none:?}");
    }
    assert!(
        !sources.is_empty(),
        "AKIT_SYNC_MATRIX_SOURCES picks no source"
    );
    let size = size();
    let sinks = Arc::new(sinks);
    let size = Arc::new(size);
    let handles: Vec<_> = sources
        .into_iter()
        .map(|src| {
            let (sinks, size) = (Arc::clone(&sinks), Arc::clone(&size));
            let name = src.name.clone();
            let h = std::thread::Builder::new()
                .name(format!("matrix-{name}"))
                .spawn(move || run_source(&src, &|run| sinks::setup(&sinks, run), &size))
                .unwrap();
            (name, h)
        })
        .collect();
    let failed: Vec<String> = handles
        .into_iter()
        .filter_map(|(name, h)| h.join().is_err().then_some(name))
        .collect();
    assert!(failed.is_empty(), "the matrix failed for {failed:?}");
}
