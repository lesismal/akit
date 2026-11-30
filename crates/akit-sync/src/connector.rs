//! What connectors and transforms are (fit's `sync/connector.go`): a [`Source`] reads records, a
//! [`Transform`] changes them, a [`Sink`] writes them, each a module of the namespace
//! `sync.sources`, `sync.transforms` or `sync.sinks`; a [`Codec`] (`sync.codecs`, I172) turns
//! bytes into records and records into bytes for the connectors that read and write bytes. A
//! [`Ctx`] tells them the pipeline stops.
//!
//! None runs on an akio I/O thread: each pipeline runs on threads of its own, a bounded number of
//! them, and a connector may block on them, as long as it returns once its `Ctx` is done.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use akit_config::sync::{SinkModule, Source as SourceConf, Transform as TransformConf};
use akit_config::value::Value as Params;

use crate::record::Record;
use crate::value::Time;

/// The namespace of sources.
pub const SOURCES: &str = "sync.sources";
/// The namespace of sinks.
pub const SINKS: &str = "sync.sinks";
/// The namespace of transforms.
pub const TRANSFORMS: &str = "sync.transforms";
/// The namespace of codecs (I172).
pub const CODECS: &str = "sync.codecs";

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

type Hook = Box<dyn FnOnce() + Send>;

struct CtxInner {
    done: AtomicBool,
    /// The hooks, each with the key [`Ctx::on_cancel`] gave it, and the next key.
    m: Mutex<(Vec<(u64, Hook)>, u64)>,
    cv: Condvar,
}

/// Tells the connectors of a pipeline's run that it stops (Go's `context.Context`, as fit's
/// connectors take one): once [`cancel`](Ctx::cancel)ed it stays done, its waits return, and the
/// hooks given to [`on_cancel`](Ctx::on_cancel) run.
#[derive(Clone)]
pub struct Ctx(Arc<CtxInner>);

impl fmt::Debug for Ctx {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ctx")
            .field("done", &self.is_done())
            .finish()
    }
}

impl Default for Ctx {
    fn default() -> Ctx {
        Ctx::new()
    }
}

impl Ctx {
    /// A context not done.
    #[must_use]
    pub fn new() -> Ctx {
        Ctx(Arc::new(CtxInner {
            done: AtomicBool::new(false),
            m: Mutex::new((Vec::new(), 0)),
            cv: Condvar::new(),
        }))
    }

    /// A context done when `self` is, or when cancelled itself.
    #[must_use]
    pub fn child(&self) -> Ctx {
        let c = Ctx::new();
        let weak = Arc::downgrade(&c.0);
        self.on_cancel(move || {
            if let Some(inner) = weak.upgrade() {
                Ctx(inner).cancel();
            }
        });
        c
    }

    /// Whether it is done.
    #[must_use]
    pub fn is_done(&self) -> bool {
        self.0.done.load(Ordering::Acquire)
    }

    /// Makes it done: its waits return and its hooks run, on this thread. It must not be called
    /// holding a lock a hook takes.
    pub fn cancel(&self) {
        let hooks = {
            let mut g = lock(&self.0.m);
            if self.0.done.swap(true, Ordering::AcqRel) {
                return;
            }
            std::mem::take(&mut g.0)
        };
        self.0.cv.notify_all();
        for (_, h) in hooks {
            h();
        }
    }

    /// Runs `f` once it is done: at once, here, when it is already. The key it returns takes
    /// the hook back with [`forget`](Ctx::forget), as one that outlives what `f` serves must, so
    /// that a long run's hooks stay bounded; `None` when `f` ran at once.
    pub fn on_cancel(&self, f: impl FnOnce() + Send + 'static) -> Option<u64> {
        {
            let mut g = lock(&self.0.m);
            if !self.0.done.load(Ordering::Acquire) {
                let key = g.1;
                g.1 = g.1.wrapping_add(1);
                g.0.push((key, Box::new(f)));
                return Some(key);
            }
        }
        f();
        None
    }

    /// Drops the hook [`on_cancel`](Ctx::on_cancel) gave `key`, unrun.
    pub fn forget(&self, key: u64) {
        lock(&self.0.m).0.retain(|(k, _)| *k != key);
    }

    /// The hooks waiting for it to be done.
    #[doc(hidden)]
    #[must_use]
    pub fn hook_count(&self) -> usize {
        lock(&self.0.m).0.len()
    }

    /// Whether `self` and `other` are the same context (clones of one another).
    #[must_use]
    pub fn same(&self, other: &Ctx) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Waits `d`, and reports whether it waited all of it: false once it is done.
    #[must_use]
    pub fn sleep(&self, d: Duration) -> bool {
        let until = Instant::now().checked_add(d);
        let mut g = lock(&self.0.m);
        loop {
            if self.is_done() {
                return false;
            }
            let left = match until {
                Some(u) => u.saturating_duration_since(Instant::now()),
                None => Duration::from_secs(3600),
            };
            if left.is_zero() {
                return true;
            }
            g = self
                .0
                .cv
                .wait_timeout(g, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Waits until it is done, `d` at most, and reports whether it is.
    #[must_use]
    pub fn wait(&self, d: Duration) -> bool {
        !self.sleep(d) || self.is_done()
    }
}

/// [`Run::emit`]'s error: the pipeline stops, and the source returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stopped;

impl fmt::Display for Stopped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("sync: the pipeline is stopping")
    }
}

impl std::error::Error for Stopped {}

/// What a source's [`Source::run`] is given.
pub struct Run<'a> {
    /// The checkpoint: the position of the last record every sink acknowledged that ends a
    /// transaction; `None` when there is none, and the source starts where its params say.
    pub from: Option<String>,
    /// The pipeline's mode is `once`: the source stops at its end rather than wait for more.
    pub once: bool,
    /// The pipeline's name.
    pub pipeline: &'a str,
    pub(crate) emit: &'a (dyn Fn(Record) -> Result<(), Stopped> + Sync),
    /// What [`save_start`](Run::save_start) calls, when not `None`: the pipeline's, in a run
    /// that is not a job's (fit's `Run.Start`).
    pub(crate) start: Option<&'a StartFn<'a>>,
    /// What [`emit_position`](Run::emit_position) calls, when not `None`: the pipeline's, which
    /// calls the position's closure only when it takes a position-only record now (fit's
    /// `Run.Positions`).
    pub(crate) positions: Option<&'a PositionsFn<'a>>,
    /// What [`report_lag`](Run::report_lag) calls, when not `None`: the pipeline's, which keeps
    /// the lag for its status (fit's `Run.Lag`).
    pub(crate) lag: Option<&'a LagFn<'a>>,
}

/// What [`Run::save_start`] calls: saves a position as the pipeline's checkpoint.
pub type StartFn<'a> = dyn Fn(&str) -> Result<(), String> + Sync + 'a;

/// What [`Run::emit_position`] calls: takes a position-only record of the position the closure
/// gives, when the pipeline takes one now.
pub type PositionsFn<'a> = dyn Fn(&mut dyn FnMut() -> String) -> Result<(), Stopped> + Sync + 'a;

/// What [`Run::report_lag`] calls: keeps a source's lag.
pub type LagFn<'a> = dyn Fn(SourceLag) + Sync + 'a;

/// How far behind its server's head a source is (fit's `SourceLag`): a PostgreSQL slot's or a
/// binlog's bytes, a Kafka partition's offsets, a queue's messages. It is the source's own count,
/// in its own unit, as of `at`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceLag {
    /// How far behind, never below 0.
    pub behind: i64,
    /// [`LAG_BYTES`], [`LAG_OFFSETS`] or [`LAG_MESSAGES`].
    pub unit: String,
    /// When the source said it.
    pub at: Time,
}

/// A [`SourceLag`] in bytes: a replication slot's, a binlog's, a change log's.
pub const LAG_BYTES: &str = "bytes";
/// A [`SourceLag`] in offsets: a Kafka partition's.
pub const LAG_OFFSETS: &str = "offsets";
/// A [`SourceLag`] in messages a broker holds for the source and has not sent it yet: a
/// RabbitMQ queue's ready ones, a JetStream consumer's pending ones.
pub const LAG_MESSAGES: &str = "messages";

impl fmt::Debug for Run<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Run")
            .field("from", &self.from)
            .field("once", &self.once)
            .field("pipeline", &self.pipeline)
            .field("start", &self.start.is_some())
            .field("positions", &self.positions.is_some())
            .field("lag", &self.lag.is_some())
            .finish_non_exhaustive()
    }
}

impl<'a> Run<'a> {
    /// A run handing the records to `emit`: for a connector's tests, which run a source alone
    /// (I173); a pipeline makes its own.
    #[must_use]
    pub fn new(
        from: Option<String>,
        once: bool,
        pipeline: &'a str,
        emit: &'a (dyn Fn(Record) -> Result<(), Stopped> + Sync),
    ) -> Run<'a> {
        Run {
            from,
            once,
            pipeline,
            emit,
            start: None,
            positions: None,
            lag: None,
        }
    }

    /// The run with `start` as what [`save_start`](Run::save_start) calls: for a connector's
    /// tests, to see the start its source saves.
    #[must_use]
    pub fn with_start(mut self, start: &'a StartFn<'a>) -> Run<'a> {
        self.start = Some(start);
        self
    }

    /// The run with `positions` as what [`emit_position`](Run::emit_position) calls: for a
    /// connector's tests, to see the position-only records its source emits.
    #[must_use]
    pub fn with_positions(mut self, positions: &'a PositionsFn<'a>) -> Run<'a> {
        self.positions = Some(positions);
        self
    }

    /// The run with `lag` as what [`report_lag`](Run::report_lag) calls: for a connector's
    /// tests, to see the lag its source reports.
    #[must_use]
    pub fn with_lag(mut self, lag: &'a LagFn<'a>) -> Run<'a> {
        self.lag = Some(lag);
        self
    }

    /// Hands a record on, once the queue has room for it: a full queue holds the source here.
    /// Records of one transaction are emitted one after the other, the first with `tx.first`
    /// and the last with `tx.last`, and `position` is set on those the source can resume after.
    ///
    /// # Errors
    ///
    /// [`Stopped`] once the pipeline stops, which the source returns.
    pub fn emit(&self, r: Record) -> Result<(), Stopped> {
        (self.emit)(r)
    }

    /// Gives the pipeline, when it has no checkpoint (`from` is `None`), the position a run
    /// started again would resume from, before the source emits its first record: a source that
    /// reads a snapshot then a stream gives its stream's start with none of the snapshot read,
    /// calling `run.save_start(stream_start)` before its first record (fit's `Run.SaveStart`).
    /// The pipeline saves it as its checkpoint at once, so that a run killed before any record
    /// is acknowledged starts again from it, replaying the stream from that start over a new
    /// snapshot, rather than from nothing: a new snapshot and a stream from its own, later
    /// start, which would lose the changes between the two (the deletes of rows the first run
    /// wrote among them). It does nothing when the run has a checkpoint, in a job (mode `once`)
    /// and for an empty position.
    ///
    /// # Errors
    ///
    /// [`Stopped`]'s once the pipeline stops (killed), or why the checkpoint file was not
    /// written; the source returns it.
    pub fn save_start(&self, pos: &str) -> Result<(), String> {
        match self.start {
            Some(f) if self.from.is_none() && !pos.is_empty() => f(pos),
            _ => Ok(()),
        }
    }

    /// Hands on a position-only record (fit's `Run.EmitPosition`): a position the source can
    /// resume from, past records it read and did not emit, as a binlog's or a change table's
    /// transactions of tables the source does not read. It flows through the queue in order,
    /// and the checkpoint moves to it once every record emitted before it is acknowledged; no
    /// transform or sink sees it, and it counts as no record read or written. Without it, a
    /// source reading a quiet table behind a busy log keeps an old checkpoint, which a restart
    /// after the server dropped that part of the log cannot resume from, though nothing was
    /// lost. The source is told of its position, as of a record's, by
    /// [`Source::acknowledged`].
    ///
    /// A source calls it at a transaction's boundary, after a stretch that held none of its
    /// records, as often as it likes: `run.emit_position(|| pos)`. The pipeline calls `pos`,
    /// and queues the record, only when no record, of either kind, was emitted for its
    /// `checkpoint_interval`, so that a busy source's records move the checkpoint themselves.
    /// An empty position moves nothing.
    ///
    /// # Errors
    ///
    /// [`emit`](Run::emit)'s: [`Stopped`] once the pipeline stops. `Ok` when the pipeline takes
    /// none now, and when the run has no pipeline's hook (a connector's test of its own).
    pub fn emit_position(&self, pos: impl FnOnce() -> String) -> Result<(), Stopped> {
        let Some(f) = self.positions else {
            return Ok(());
        };
        let mut pos = Some(pos);
        f(&mut || pos.take().map_or_else(String::new, |p| p()))
    }

    /// Tells the pipeline the source is `behind` its server's head, in `unit` ([`LAG_BYTES`],
    /// [`LAG_OFFSETS`], [`LAG_MESSAGES`]), as it learns it: from a keepalive, a fetch's high
    /// watermark (fit's `Run.ReportLag`). Below 0 counts as 0; the time is now. The pipeline's
    /// status shows the last one. It does not block, and does nothing without the pipeline's
    /// hook.
    pub fn report_lag(&self, behind: i64, unit: &str) {
        if let Some(f) = self.lag {
            f(SourceLag {
                behind: behind.max(0),
                unit: unit.to_owned(),
                at: Time::now(),
            });
        }
    }
}

/// A source: reads records. A module of `sync.sources`.
pub trait Source: Send + Sync {
    /// Reads records from where `run.from` says, in order, handing each to [`Run::emit`], until
    /// `ctx` is done or the source reaches its end. `Ok` at its end stops the pipeline, its
    /// checkpoint written; an error restarts the pipeline from its checkpoint after a backoff,
    /// and `run` is called again.
    ///
    /// # Errors
    ///
    /// Why the source cannot go on; [`Stopped`]'s once the pipeline stops.
    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String>;

    /// The source as a [`Chunker`], when it can split its snapshot into chunks (I174, fit's
    /// `Chunker`): a job (a pipeline of mode `once`) then reads it in chunks, several at once.
    /// `None`, the default, reads it whole with [`run`](Source::run).
    fn chunker(&self) -> Option<&dyn Chunker> {
        None
    }

    /// Tells the source, as the pipeline goes, of each position up to which every sink has
    /// acknowledged every record (one on_error took counting as acknowledged), on a record that
    /// ends a transaction: the checkpoint's mark, before it is saved (fit's `Acknowledger`). A
    /// source whose server keeps its place (a message queue's deliveries) acknowledges up to it
    /// then. Positions come in order, though a call may come after a later one's, and never for
    /// a job reading its snapshot in chunks. It must not block, and must not emit. The default
    /// does nothing.
    fn acknowledged(&self, _position: &str) {}

    /// Takes a checkpoint once it is saved (fit's `Confirmer`): `position`, the position of a
    /// record every sink has acknowledged, written to the checkpoint file. A source whose server
    /// keeps its data until told it may let it go (a PostgreSQL slot, I185) tells it here, never
    /// before: [`acknowledged`](Source::acknowledged) comes before the save. It is called on the
    /// pipeline's checkpoint thread, while the source runs, and must not block. Nothing by
    /// default.
    fn confirm(&self, _position: &str) {}

    /// Checks that the source reaches what it reads, as a database's connector connects and
    /// authenticates, without reading records (I195, fit's `Tester` and `WarningTester`): `Ok`
    /// with what it found that passes but loses data, as warnings. It may be called while the
    /// source runs, on a thread of the Admin API's, and returns once `ctx` is done. `None`, the
    /// default, is a source with no test: a dry run reads from it instead.
    fn connection_test(&self, _ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        None
    }
}

/// The most chunks a snapshot may be split into (fit's `MaxChunks`).
pub const MAX_CHUNKS: usize = 100_000;

/// A part of a source's snapshot: a range of keys of a namespace (fit's `Chunk`), as a job's
/// checkpoint keeps it in `job.chunks`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Chunk {
    /// The table, index or collection the chunk is of, when the source reads several; empty
    /// otherwise.
    pub namespace: String,
    /// The chunk's lowest key, included, in the source's own JSON form (compact); `None` is
    /// unbounded.
    pub lo: Option<String>,
    /// The key the chunk ends before, in the source's own JSON form (compact); `None` is
    /// unbounded.
    pub hi: Option<String>,
    /// How many records the source reckons the chunk holds, 0 when it cannot tell: the job's ETA
    /// comes from them.
    pub rows: i64,
}

/// A [`Source`] whose snapshot can be split into chunks (I174, fit's `Chunker`), which a job
/// reads `job.max_parallel` at a time, each on a thread of its own, and resumes by chunk: a chunk
/// is not read again once every sink has acknowledged all its records. A database's table splits
/// by ranges of its primary key, a collection by ranges of `_id`, an index by ranges of `_id` or
/// by slices of a point in time.
///
/// How a job runs one: when the job starts, [`chunks`](Chunker::chunks) plans the whole snapshot,
/// and the plan is kept in the job's checkpoint (`job.chunks`), so that a job resumed reads the
/// chunks it planned even if the data has changed since. The runtime then calls
/// [`read_chunk`](Chunker::read_chunk) for each chunk not done, on up to `job.max_parallel`
/// threads of its own (never an I/O thread: a reader may block on its connection, as long as it
/// returns once its `Ctx` is done). The records a chunk's reader emits carry positions of the
/// chunk's own; the runtime keeps them, as the position of each chunk under way, in the job's
/// position (`{"done": "0-41,43", "at": [{"chunk": 42, "from": <the chunk's position>}]}`), so a
/// chunk interrupted is read again after the last of its records every sink acknowledged.
/// Records are handed on one at a time through the pipeline's bounded queue: a full queue holds
/// the readers. Their transactions are dropped (chunks read at once interleave): each record is
/// a transaction of its own.
pub trait Chunker: Send + Sync {
    /// Plans the snapshot as chunks, in the order they are read; none says the source is not
    /// split, and [`Source::run`] reads it whole. It is called when a job starts (on the
    /// pipeline's thread, `ctx` done once the pipeline stops). At most [`MAX_CHUNKS`].
    ///
    /// # Errors
    ///
    /// Why the snapshot cannot be planned: the job starts again after a backoff.
    fn chunks(&self, ctx: &Ctx) -> Result<Vec<Chunk>, String>;

    /// Reads `chunk`, handing each record to `emit` in order: from its start when `from` is
    /// `None`, or after the record whose position `from` is. A record's `position`, when set, is
    /// the chunk's own (compact JSON), a place `read_chunk` can be given again as `from`; set it
    /// on every record, or on as many as the source can resume after. It returns `Ok` at the
    /// chunk's end, and [`Stopped`]'s error, `ctx`'s or its own otherwise; an error restarts the
    /// job from its checkpoint after a backoff. It is called on a reader thread of the job's,
    /// several chunks at once, each on its own.
    ///
    /// # Errors
    ///
    /// Why the chunk cannot be read on.
    fn read_chunk(
        &self,
        ctx: &Ctx,
        chunk: &Chunk,
        from: Option<&str>,
        emit: &mut dyn FnMut(Record) -> Result<(), Stopped>,
    ) -> Result<(), String>;
}

/// A sink's error about a batch (fit's `BatchError` and `Permanent`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteError {
    /// The record of the batch that failed, those before it written; `None` when none was.
    pub index: Option<usize>,
    /// What went wrong.
    pub error: String,
    /// Trying again cannot cure it: the record goes to `on_error` at once.
    pub permanent: bool,
}

impl WriteError {
    /// An error for which none of the batch was written.
    #[must_use]
    pub fn whole(error: impl Into<String>) -> WriteError {
        WriteError {
            index: None,
            error: error.into(),
            permanent: false,
        }
    }

    /// An error about record `index` of the batch, those before it written.
    #[must_use]
    pub fn at(index: usize, error: impl Into<String>) -> WriteError {
        WriteError {
            index: Some(index),
            error: error.into(),
            permanent: false,
        }
    }

    /// The error, marked as one trying again cannot cure.
    #[must_use]
    pub fn permanent(mut self) -> WriteError {
        self.permanent = true;
        self
    }
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.index {
            Some(i) => write!(f, "record {i} of the batch: {}", self.error),
            None => f.write_str(&self.error),
        }
    }
}

/// A sink: writes records. A module of `sync.sinks`.
pub trait Sink: Send + Sync {
    /// Writes a batch, in order. `Ok` acknowledges every record in it. A batch is written
    /// again, or from the record that failed, so writes must be idempotent. It is called on one
    /// thread at a time, unless [`parallel_writes`](Sink::parallel_writes) says otherwise, and
    /// returns once `ctx` is done.
    ///
    /// # Errors
    ///
    /// How much of the batch was written, and why not the rest.
    fn write(&self, ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError>;

    /// Whether [`write`](Sink::write) may be called on several threads at once (I174, fit's
    /// `ParallelSink`); `false`, the default, gives the sink one writer. A job reading a chunked
    /// snapshot gives such a sink `job.max_parallel` writers, each a thread of its own with its
    /// own batches: a record read from a chunk goes to the writer of the reader that read it, so
    /// that a writer's batches hold runs of one chunk's keys, as a table's key order has them,
    /// rather than keys from across the table, which contend for the same pages in a B-tree's
    /// sink; any other record goes to the writer its key's hash picks (FNV-1a of its canonical
    /// JSON; by sequence without a key). Either way one key, read once, is never written out of
    /// order. A stream, and a job whose source does not split, keep one writer: their records
    /// carry transactions and a key's successive changes. The database sinks say `true`; a sink
    /// that keeps one file, or one ordered log, says `false`.
    fn parallel_writes(&self) -> bool {
        false
    }

    /// Whether the sink keeps the pipeline's checkpoint itself, written in the same transaction
    /// of its server's as the records it covers, as its params say (`checkpoint: sink`; fit's
    /// `CheckpointSink`, its I191): a crash between the sink's commit and the checkpoint file
    /// then replays nothing into it, for the run starts from the sink's position. `false` by
    /// default. It does not block.
    ///
    /// A checkpoint the sink keeps is used only while it is of the file's lineage, which a new
    /// job from the source's start changes, so that it is not undone by a sink's older
    /// position; and only when every sink of the pipeline keeps the same position, the file
    /// serving otherwise. A job reading a snapshot in chunks uses its file alone.
    fn keeps_checkpoint(&self) -> bool {
        false
    }

    /// Called before each run of a pipeline whose sink
    /// [keeps the checkpoint](Sink::keeps_checkpoint), on the pipeline's thread, and returns
    /// once `ctx` is done. It returns the position the sink keeps for `pipeline`, compacted or
    /// not, and the lineage it was written with; `None` when it holds none. From then on each
    /// transaction the sink commits writes, under `pipeline`, the position of its last record
    /// that ends a source transaction, with `lineage`. What the sink held from an earlier run
    /// and did not commit is dropped: the run starts at or before it.
    ///
    /// # Errors
    ///
    /// Why the position cannot be read, which retries the run.
    fn read_checkpoint(
        &self,
        ctx: &Ctx,
        pipeline: &str,
        lineage: &str,
    ) -> Result<Option<(String, String)>, String> {
        let _ = (ctx, pipeline, lineage);
        Ok(None)
    }

    /// Checks that the sink reaches what it writes, as a database's connector connects and
    /// authenticates, writing no record (I195, fit's `Tester` and `WarningTester`): `Ok` with
    /// what it found that passes but loses data, as warnings. It may be called while the sink
    /// writes, on a thread of the Admin API's, and returns once `ctx` is done. `None`, the
    /// default, is a sink with no test.
    fn connection_test(&self, _ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        None
    }
}

/// A transform: changes records on their way from the source to the sinks. A module of
/// `sync.transforms`.
pub trait Transform: Send {
    /// Hands `emit` what `r` becomes: nothing to drop it, `r` or a change of it
    /// ([`Record::own`]), or several records to split it. It is called on the pipeline's
    /// dispatcher thread, record after record, and must not block (beyond a bound of its own).
    ///
    /// # Errors
    ///
    /// Why the record fails, which `on_error` then takes.
    fn apply(&mut self, r: Arc<Record>, emit: &mut dyn FnMut(Arc<Record>)) -> Result<(), String>;

    /// The transform as a [`BatchTransform`], when it takes records several at a time: the
    /// dispatcher then hands it every record it holds at once (fit's `BatchTransform`, its
    /// decision 1 of I165).
    fn as_batch(&mut self) -> Option<&mut dyn BatchTransform> {
        None
    }

    /// Called on the dispatcher's thread as each run of the pipeline starts, with the run's
    /// `ctx`, done once the run stops: a transform that waits on the network (`embed`) gives up
    /// then rather than hold the stop. Nothing by default.
    fn bind(&mut self, ctx: &Ctx) {
        let _ = ctx;
    }
}

/// A [`Transform`] that takes records several at a time, as a WASM plugin does, to spare a call
/// for each.
pub trait BatchTransform {
    /// Hands `emit(i, o)` what `input[i]` becomes, as [`Transform::apply`] would, in order: `i`
    /// never goes back. `fail(i, err)` fails `input[i]`, dropping what it became. It is called on
    /// the dispatcher's thread and returns within a bound of its own.
    ///
    /// # Errors
    ///
    /// Why every record of `input` fails.
    fn apply_batch(
        &mut self,
        input: &[Arc<Record>],
        emit: &mut dyn FnMut(usize, Arc<Record>),
        fail: &mut dyn FnMut(usize, String),
    ) -> Result<(), String>;
}

/// A codec (fit's `Codec`): turns bytes into records and records into bytes, for the sources
/// that read bytes (file lines, Kafka messages, HTTP bodies, S3 objects) and the sinks that write
/// them. A module of `sync.codecs`.
pub trait Codec: Send + Sync {
    /// Hands `emit` the records `data` holds.
    ///
    /// # Errors
    ///
    /// Why `data` cannot be read.
    fn decode(&self, data: &[u8], emit: &mut dyn FnMut(Record)) -> Result<(), String>;

    /// Appends `recs`, encoded, to `b`; on an error `b` is as it was.
    ///
    /// # Errors
    ///
    /// Why `recs` cannot be written.
    fn encode(&self, b: &mut Vec<u8>, recs: &[Arc<Record>]) -> Result<(), String>;

    /// Reads a message's key, for a codec whose format has keys of its own (fit's `KeyDecoder`):
    /// Debezium's key events hold the row's key columns, which the source `kafka` gives a record
    /// that has no key of its own rather than the key's text. `None`, the default, for a codec
    /// that reads no keys.
    fn decode_key(&self, _key: &[u8]) -> Option<Result<crate::value::Value, String>> {
        None
    }
}

/// Makes a source of its params.
pub type NewSource = Arc<dyn Fn(Option<&Params>) -> Result<Arc<dyn Source>, String> + Send + Sync>;
/// Makes a sink of its params.
pub type NewSink = Arc<dyn Fn(Option<&Params>) -> Result<Arc<dyn Sink>, String> + Send + Sync>;
/// Makes a transform of its params.
pub type NewTransform =
    Arc<dyn Fn(Option<&Params>) -> Result<Box<dyn Transform>, String> + Send + Sync>;
/// Makes a transform of its config, params read by akit-config (`Transform::Embed`), with the
/// registry for the engine it may need, as [`NewSinkOf`] a sink.
pub type NewTransformOf =
    Arc<dyn Fn(&TransformConf, &Registry) -> Result<Box<dyn Transform>, String> + Send + Sync>;
/// Makes a codec of its params.
pub type NewCodec = Arc<dyn Fn(Option<&Params>) -> Result<Arc<dyn Codec>, String> + Send + Sync>;
/// Makes a source of its config, params read by akit-config (`Source::File` and the like), with
/// the registry for the codec and the engine it may need (I173).
pub type NewSourceOf =
    Arc<dyn Fn(&SourceConf, &Registry) -> Result<Arc<dyn Source>, String> + Send + Sync>;
/// Makes a sink of its config, as [`NewSourceOf`] a source.
pub type NewSinkOf =
    Arc<dyn Fn(&SinkModule, &Registry) -> Result<Arc<dyn Sink>, String> + Send + Sync>;

/// The modules of `sync.sources`, `sync.sinks`, `sync.transforms` and `sync.codecs` beyond
/// those the config reads itself (`generate`, `memory`, `stdout`, the built-in transforms and
/// `wasm`): what a pipeline's other module names are found in, by name; and the engine the
/// modules that reach the network run their clients on.
#[derive(Clone, Default)]
pub struct Registry {
    sources: BTreeMap<String, NewSourceOf>,
    sinks: BTreeMap<String, NewSinkOf>,
    transforms: BTreeMap<String, NewTransformOf>,
    codecs: BTreeMap<String, NewCodec>,
    engine: Option<Arc<akio::Engine>>,
}

impl fmt::Debug for Registry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Registry")
            .field("sources", &self.sources.keys().collect::<Vec<_>>())
            .field("sinks", &self.sinks.keys().collect::<Vec<_>>())
            .field("transforms", &self.transforms.keys().collect::<Vec<_>>())
            .field("codecs", &self.codecs.keys().collect::<Vec<_>>())
            .field("engine", &self.engine.is_some())
            .finish()
    }
}

impl Registry {
    /// akit-sync's: none beyond the config's own. The connectors of crates of their own
    /// (`akit-sync-file` and those after it) are added by their `register`, which `akit`
    /// calls in `sync_registry`.
    #[must_use]
    pub fn standard() -> Registry {
        Registry::default()
    }

    /// Adds the source `name`, of a module whose params the config keeps as written
    /// (`Source::Module`).
    #[must_use]
    pub fn source(
        self,
        name: &str,
        f: impl Fn(Option<&Params>) -> Result<Arc<dyn Source>, String> + Send + Sync + 'static,
    ) -> Registry {
        self.source_of(name, move |s, _| match s {
            SourceConf::Module(m) => f(m.params.as_ref()),
            other => Err(format!(
                "the source {:?} has params of its own",
                other.name()
            )),
        })
    }

    /// Adds the source `name`, made of its config as akit-config reads it (I173): the variant
    /// of `akit_config::sync::Source` whose `name()` is `name`.
    #[must_use]
    pub fn source_of(
        mut self,
        name: &str,
        f: impl Fn(&SourceConf, &Registry) -> Result<Arc<dyn Source>, String> + Send + Sync + 'static,
    ) -> Registry {
        self.sources.insert(name.to_owned(), Arc::new(f));
        self
    }

    /// Adds the sink `name`, of a module whose params the config keeps as written
    /// (`SinkModule::Module`).
    #[must_use]
    pub fn sink(
        self,
        name: &str,
        f: impl Fn(Option<&Params>) -> Result<Arc<dyn Sink>, String> + Send + Sync + 'static,
    ) -> Registry {
        self.sink_of(name, move |s, _| match s {
            SinkModule::Module(m) => f(m.params.as_ref()),
            other => Err(format!("the sink {:?} has params of its own", other.name())),
        })
    }

    /// Adds the sink `name`, made of its config as akit-config reads it (I173), as
    /// [`source_of`](Registry::source_of) a source.
    #[must_use]
    pub fn sink_of(
        mut self,
        name: &str,
        f: impl Fn(&SinkModule, &Registry) -> Result<Arc<dyn Sink>, String> + Send + Sync + 'static,
    ) -> Registry {
        self.sinks.insert(name.to_owned(), Arc::new(f));
        self
    }

    /// Runs the modules' clients (a `wasm` connector's HTTP requests) on `engine`, the role's;
    /// without one, their requests fail.
    #[must_use]
    pub fn engine(mut self, engine: Arc<akio::Engine>) -> Registry {
        self.engine = Some(engine);
        self
    }

    /// Adds the codec `name`.
    #[must_use]
    pub fn codec(
        mut self,
        name: &str,
        f: impl Fn(Option<&Params>) -> Result<Arc<dyn Codec>, String> + Send + Sync + 'static,
    ) -> Registry {
        self.codecs.insert(name.to_owned(), Arc::new(f));
        self
    }

    /// The codec `name`, `wasm` included, made of its params.
    ///
    /// # Errors
    ///
    /// No such codec, or params it refuses.
    pub fn new_codec(&self, name: &str, params: Option<&Params>) -> Result<Arc<dyn Codec>, String> {
        match self.codecs.get(name) {
            Some(f) => f(params),
            None => Err(format!("no module {name:?} in {CODECS}")),
        }
    }

    pub(crate) fn engine_of(&self) -> Option<&Arc<akio::Engine>> {
        self.engine.as_ref()
    }

    /// Adds the transform `name`, of a module whose params the config keeps as written
    /// (`Transform::Module`).
    #[must_use]
    pub fn transform(
        self,
        name: &str,
        f: impl Fn(Option<&Params>) -> Result<Box<dyn Transform>, String> + Send + Sync + 'static,
    ) -> Registry {
        self.transform_of(name, move |t, _| match t {
            TransformConf::Module(m) => f(m.params.as_ref()),
            other => Err(format!(
                "the transform {:?} has params of its own",
                other.name()
            )),
        })
    }

    /// Adds the transform `name`, made of its config as akit-config reads it (`embed`), as
    /// [`sink_of`](Registry::sink_of) a sink.
    #[must_use]
    pub fn transform_of(
        mut self,
        name: &str,
        f: impl Fn(&TransformConf, &Registry) -> Result<Box<dyn Transform>, String>
        + Send
        + Sync
        + 'static,
    ) -> Registry {
        self.transforms.insert(name.to_owned(), Arc::new(f));
        self
    }

    pub(crate) fn new_source(&self, name: &str) -> Option<&NewSourceOf> {
        self.sources.get(name)
    }

    pub(crate) fn new_sink(&self, name: &str) -> Option<&NewSinkOf> {
        self.sinks.get(name)
    }

    /// The engine the modules' clients run on, when the role gave one.
    #[must_use]
    pub fn engine_ref(&self) -> Option<&Arc<akio::Engine>> {
        self.engine.as_ref()
    }

    pub(crate) fn new_transform(&self, name: &str) -> Option<&NewTransformOf> {
        self.transforms.get(name)
    }
}
