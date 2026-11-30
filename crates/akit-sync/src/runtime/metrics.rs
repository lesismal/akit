//! What a pipeline's sinks and dead letters did, its metrics and its error logs (I196, fit's
//! `sync/metrics.go`, its I189): each sink's records and bytes written, batches tried, errors,
//! retries and records failed; the dead letters written, not written and replayed, and the
//! `dead_letters` file's; the `akit_sync_*` families the role hands `/metrics`, from the status;
//! and the pipeline's error lines, at most one each 10 s, the next saying how many were held.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use akit_observe::MetricWriter;
use akit_observe::logger::Level;

use super::{Pipe, Runtime, Status};
use crate::connector::lock;
use crate::deadletters::DeadLetterStore;
use crate::json;

/// What one sink did since the pipeline started (fit's `sinkMeter`).
#[derive(Debug, Default)]
pub(crate) struct SinkMeter {
    records: AtomicU64,
    bytes: AtomicU64,
    batches: AtomicU64,
    errors: AtomicU64,
    retries: AtomicU64,
    failed: AtomicU64,
}

impl SinkMeter {
    /// Counts a write tried: `n` records of `bytes` written, and whether it failed.
    pub(crate) fn wrote(&self, n: usize, bytes: u64, failed: bool) {
        self.batches.fetch_add(1, Ordering::Relaxed);
        if failed {
            self.errors.fetch_add(1, Ordering::Relaxed);
        }
        self.records
            .fetch_add(u64::try_from(n).unwrap_or(u64::MAX), Ordering::Relaxed);
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
    }

    /// Counts a write tried again after one failed.
    pub(crate) fn retried(&self) {
        self.retries.fetch_add(1, Ordering::Relaxed);
    }

    /// Counts a record the sink still failed once its attempts were spent.
    pub(crate) fn failed(&self) {
        self.failed.fetch_add(1, Ordering::Relaxed);
    }
}

/// What became of a pipeline's dead letters since it started.
#[derive(Debug, Default)]
pub(crate) struct DeadLetterMeter {
    written: AtomicU64,
    not_written: AtomicU64,
    pub(crate) replayed: AtomicU64,
}

impl DeadLetterMeter {
    pub(crate) fn written(&self) {
        self.written.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn not_written(&self) {
        self.not_written.fetch_add(1, Ordering::Relaxed);
    }
}

/// What a sink did, as the status shows it (fit's `SinkStatus`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SinkStatus {
    /// The sink's name.
    pub name: String,
    /// Records it wrote.
    pub records: u64,
    /// Their size, as the queue reckons it.
    pub bytes: u64,
    /// Writes of batches it was asked for, each attempt.
    pub batches: u64,
    /// Writes of batches it failed.
    pub errors: u64,
    /// Writes tried again after one failed.
    pub retries: u64,
    /// Records it still failed once their attempts were spent.
    pub failed: u64,
}

/// What became of a pipeline's dead letters, with a `dead_letter` sink (fit's
/// `DeadLetterStatus`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeadLetterStatus {
    /// Records written to the `dead_letter` sink.
    pub written: u64,
    /// Records it could not take.
    pub not_written: u64,
    /// Dead letters replayed to the sinks.
    pub replayed: u64,
    /// The file, when the sink is `dead_letters`.
    pub store: Option<DeadLetterStore>,
}

impl Pipe {
    /// Adds the sinks' and the dead letters' counts to `st` (fit's `fillMetrics`).
    pub(super) fn fill_metrics(&self, st: &mut Status) {
        st.sinks = self
            .cfg
            .sinks
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let m = self.ctl.sinks.get(i);
                let get =
                    |f: fn(&SinkMeter) -> &AtomicU64| m.map_or(0, |m| f(m).load(Ordering::Relaxed));
                SinkStatus {
                    name: s.name.clone(),
                    records: get(|m| &m.records),
                    bytes: get(|m| &m.bytes),
                    batches: get(|m| &m.batches),
                    errors: get(|m| &m.errors),
                    retries: get(|m| &m.retries),
                    failed: get(|m| &m.failed),
                }
            })
            .collect();
        if self.cfg.dead_letter.is_some() {
            let d = &self.ctl.dead_letters;
            st.dead_letters = Some(DeadLetterStatus {
                written: d.written.load(Ordering::Relaxed),
                not_written: d.not_written.load(Ordering::Relaxed),
                replayed: d.replayed.load(Ordering::Relaxed),
                store: self.modules.dead_letters.as_ref().map(|d| d.status()),
            });
        }
    }

    /// The meter of sink `i`.
    pub(crate) fn sink_meter(&self, i: usize) -> Option<&SinkMeter> {
        self.ctl.sinks.get(i)
    }

    /// The pipeline's dead letters' counts.
    pub(crate) fn dead_letter_meter(&self) -> &DeadLetterMeter {
        &self.ctl.dead_letters
    }

    /// Logs a warning of a failure the pipeline goes on after (a sink's attempt, a transform's
    /// failure, a record skipped, a dead letter written or not), at most one each
    /// [`ERR_LOG_EVERY`]; the next line logged says how many were held back (fit's `logErr`).
    pub(crate) fn log_err(&self, msg: &str) {
        if let Some(line) = lock(&self.err_log).take(Instant::now(), msg) {
            self.log(Level::Warn, &line);
        }
    }
}

/// How often a pipeline logs its errors at most.
pub(crate) const ERR_LOG_EVERY: Duration = Duration::from_secs(10);

/// A pipeline's error lines held back (fit's `errLog`).
#[derive(Debug, Default)]
pub(crate) struct ErrLog {
    last: Option<Instant>,
    held: u64,
}

impl ErrLog {
    /// The line to log of `msg` at `now`, or `None` when it is held back.
    pub(crate) fn take(&mut self, now: Instant, msg: &str) -> Option<String> {
        if self
            .last
            .is_some_and(|l| now.saturating_duration_since(l) < ERR_LOG_EVERY)
        {
            self.held = self.held.saturating_add(1);
            return None;
        }
        let held = std::mem::take(&mut self.held);
        self.last = Some(now);
        Some(if held > 0 {
            format!("{msg} (and {held} more errors since the last logged)")
        } else {
            msg.to_owned()
        })
    }
}

/// The states a pipeline's state gauge names.
const STATES: [&str; 8] = [
    "starting",
    "running",
    "paused",
    "retrying",
    "finished",
    "stopped",
    "scheduled",
    "killed",
];

#[allow(clippy::cast_precision_loss)]
fn f(n: u64) -> f64 {
    n as f64
}

impl Runtime {
    /// Writes the pipelines' metrics, fit's families named akit's (decision 037): nothing when
    /// none runs (fit's `Runtime.WriteMetrics`). It reads the status, which reads no file.
    pub fn write_metrics(&self, w: &mut dyn MetricWriter) {
        let sts = self.status();
        if sts.is_empty() {
            return;
        }
        let family = |w: &mut dyn MetricWriter,
                      name: &str,
                      typ: &str,
                      help: &str,
                      value: &dyn Fn(&Status) -> Option<f64>| {
            w.family(name, typ, help);
            for st in &sts {
                if let Some(v) = value(st) {
                    w.sample(name, v, &[("pipeline", &st.name)]);
                }
            }
        };
        w.family(
            "akit_sync_pipeline_state",
            "gauge",
            "A pipeline's state: 1 for the one it is in, 0 for the others.",
        );
        for st in &sts {
            for s in STATES {
                let v = if st.state == s { 1.0 } else { 0.0 };
                w.sample(
                    "akit_sync_pipeline_state",
                    v,
                    &[("pipeline", &st.name), ("state", s)],
                );
            }
        }
        family(
            w,
            "akit_sync_records_read_total",
            "counter",
            "Records a pipeline's source read, again after a restart.",
            &|s| Some(f(s.read)),
        );
        family(
            w,
            "akit_sync_read_bytes_total",
            "counter",
            "The size of the records a pipeline's source read, as the queue reckons it.",
            &|s| Some(f(s.read_bytes)),
        );
        family(
            w,
            "akit_sync_records_acknowledged_total",
            "counter",
            "Records every sink of a pipeline acknowledged, those on_error took among them.",
            &|s| Some(f(s.acknowledged)),
        );
        family(
            w,
            "akit_sync_records_failed_total",
            "counter",
            "Records of a pipeline on_error took: skipped or written as dead letters.",
            &|s| Some(f(s.failed)),
        );
        family(
            w,
            "akit_sync_errors_total",
            "counter",
            "A pipeline's errors: failed writes (each attempt), records a transform failed, dead letters not written, the source's failures.",
            &|s| Some(f(s.errors)),
        );
        family(
            w,
            "akit_sync_queue_records",
            "gauge",
            "Records a pipeline read and its sinks have not all acknowledged yet.",
            &|s| Some(f(u64::try_from(s.queue.records).unwrap_or(u64::MAX))),
        );
        family(
            w,
            "akit_sync_queue_bytes",
            "gauge",
            "The size of the records in a pipeline's queue.",
            &|s| Some(f(s.queue.bytes)),
        );
        family(
            w,
            "akit_sync_queue_max_records",
            "gauge",
            "A pipeline's queue.max_records.",
            &|s| Some(f(u64::try_from(s.max_records).unwrap_or(u64::MAX))),
        );
        family(
            w,
            "akit_sync_queue_max_bytes",
            "gauge",
            "A pipeline's queue.max_bytes.",
            &|s| Some(f(s.max_bytes)),
        );
        family(
            w,
            "akit_sync_lag_seconds",
            "gauge",
            "How long after its commit time the last record a pipeline acknowledged was acknowledged; none when its records carry no commit time.",
            &|s| s.last_commit.map(|_| s.lag_seconds),
        );
        #[allow(clippy::cast_precision_loss)]
        family(
            w,
            "akit_sync_last_commit_timestamp_seconds",
            "gauge",
            "The commit time of the last record a pipeline acknowledged, in seconds since the Unix epoch.",
            &|s| {
                s.last_commit
                    .map(|t| (t.secs as f64 * 1e3 + f64::from(t.nanos / 1_000_000)) / 1e3)
            },
        );
        w.family(
            "akit_sync_source_lag",
            "gauge",
            "How far behind its server's head a pipeline's source is, in its unit: a slot's or a binlog's bytes, Kafka's offsets; from sources that tell it.",
        );
        for st in &sts {
            if let Some(l) = &st.source_lag {
                #[allow(clippy::cast_precision_loss)]
                w.sample(
                    "akit_sync_source_lag",
                    l.behind as f64,
                    &[("pipeline", &st.name), ("unit", &l.unit)],
                );
            }
        }
        let sink =
            |w: &mut dyn MetricWriter, name: &str, help: &str, value: fn(&SinkStatus) -> u64| {
                w.family(name, "counter", help);
                for st in &sts {
                    for s in &st.sinks {
                        w.sample(
                            name,
                            f(value(s)),
                            &[("pipeline", &st.name), ("sink", &s.name)],
                        );
                    }
                }
            };
        sink(
            w,
            "akit_sync_sink_records_total",
            "Records a sink wrote.",
            |s| s.records,
        );
        sink(
            w,
            "akit_sync_sink_bytes_total",
            "The size of the records a sink wrote, as the queue reckons it.",
            |s| s.bytes,
        );
        sink(
            w,
            "akit_sync_sink_batches_total",
            "Writes of batches a sink was asked for, each attempt.",
            |s| s.batches,
        );
        sink(
            w,
            "akit_sync_sink_errors_total",
            "Writes of batches a sink failed.",
            |s| s.errors,
        );
        sink(
            w,
            "akit_sync_sink_retries_total",
            "Writes of batches tried again after one failed.",
            |s| s.retries,
        );
        sink(
            w,
            "akit_sync_sink_failed_total",
            "Records a sink still failed once their attempts were spent.",
            |s| s.failed,
        );
        w.family(
            "akit_sync_dead_letters_total",
            "counter",
            "Records written to a pipeline's dead_letter sink (written), or that it could not take (failed).",
        );
        for st in &sts {
            if let Some(d) = &st.dead_letters {
                w.sample(
                    "akit_sync_dead_letters_total",
                    f(d.written),
                    &[("pipeline", &st.name), ("result", "written")],
                );
                w.sample(
                    "akit_sync_dead_letters_total",
                    f(d.not_written),
                    &[("pipeline", &st.name), ("result", "failed")],
                );
            }
        }
        w.family(
            "akit_sync_dead_letters_replayed_total",
            "counter",
            "Dead letters replayed to a pipeline's sinks from the Admin API.",
        );
        for st in &sts {
            if let Some(d) = &st.dead_letters {
                w.sample(
                    "akit_sync_dead_letters_replayed_total",
                    f(d.replayed),
                    &[("pipeline", &st.name)],
                );
            }
        }
        let store = |w: &mut dyn MetricWriter,
                     name: &str,
                     typ: &str,
                     help: &str,
                     value: fn(&DeadLetterStore) -> u64| {
            w.family(name, typ, help);
            for st in &sts {
                if let Some(s) = st.dead_letters.as_ref().and_then(|d| d.store.as_ref()) {
                    w.sample(name, f(value(s)), &[("pipeline", &st.name)]);
                }
            }
        };
        store(
            w,
            "akit_sync_dead_letters_kept",
            "gauge",
            "Dead letters a dead_letters sink keeps.",
            |s| u64::try_from(s.kept).unwrap_or(u64::MAX),
        );
        store(
            w,
            "akit_sync_dead_letters_kept_bytes",
            "gauge",
            "The size of the dead letters a dead_letters sink keeps, in its file.",
            |s| s.bytes,
        );
        store(
            w,
            "akit_sync_dead_letters_dropped_total",
            "counter",
            "Dead letters a dead_letters sink dropped for room, with when_full drop_oldest.",
            |s| s.dropped,
        );
    }
}

/// Appends the status's `sinks` and `dead_letters`, as Go's `encoding/json` writes fit's.
pub(super) fn append_json(st: &Status, b: &mut String) {
    if !st.sinks.is_empty() {
        b.push_str(",\"sinks\":[");
        for (i, s) in st.sinks.iter().enumerate() {
            if i > 0 {
                b.push(',');
            }
            b.push_str("{\"name\":");
            json::append_string(b, &s.name);
            b.push_str(&format!(
                ",\"records\":{},\"bytes\":{},\"batches\":{},\"errors\":{},\"retries\":{},\"failed\":{}}}",
                s.records, s.bytes, s.batches, s.errors, s.retries, s.failed
            ));
        }
        b.push(']');
    }
    if let Some(d) = &st.dead_letters {
        b.push_str(&format!(
            ",\"dead_letters\":{{\"written\":{},\"not_written\":{},\"replayed\":{}",
            d.written, d.not_written, d.replayed
        ));
        if let Some(s) = &d.store {
            b.push_str(",\"store\":");
            append_store(s, b);
        }
        b.push('}');
    }
}

/// Appends a dead letters' file's status, as fit's `DeadLetterStore`.
pub(crate) fn append_store(s: &DeadLetterStore, b: &mut String) {
    b.push_str("{\"path\":");
    json::append_string(b, &s.path);
    b.push_str(&format!(
        ",\"kept\":{},\"bytes\":{},\"max_records\":{},\"max_bytes\":{},\"dropped\":{}",
        s.kept, s.bytes, s.max_records, s.max_bytes, s.dropped
    ));
    if let Some(e) = s.error.as_deref().filter(|e| !e.is_empty()) {
        b.push_str(",\"error\":");
        json::append_string(b, e);
    }
    b.push('}');
}

#[cfg(test)]
mod tests {
    use super::*;

    /// fit's `TestLogErrHolds`: a second error within the interval is held, and the next one
    /// logged says how many were.
    #[test]
    fn log_err_holds() {
        let mut l = ErrLog::default();
        let t0 = Instant::now();
        assert_eq!(l.take(t0, "a").as_deref(), Some("a"));
        assert_eq!(l.take(t0 + Duration::from_secs(1), "b"), None);
        assert_eq!(l.take(t0 + Duration::from_secs(2), "c"), None);
        assert_eq!(
            l.take(t0 + ERR_LOG_EVERY + Duration::from_secs(1), "d")
                .as_deref(),
            Some("d (and 2 more errors since the last logged)")
        );
    }
}
