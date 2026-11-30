//! One run of a pipeline (fit's `sync/pipeline.go`), from its checkpoint until it ends, fails, is
//! stopped or killed: a source thread feeding the queue, a dispatcher thread putting each record
//! through the transforms and handing what it becomes to every sink, a thread for each sink that
//! gathers batches and writes them, and a thread saving the checkpoint.
//!
//! Each source record gets a sequence number at `emit`; it is done once every sink has
//! acknowledged every record it became (a dropped one at once). The mark moves over the
//! contiguous run of done records at the head of the queue, to the last of them that ends a
//! transaction: so the checkpoint is the minimum all sinks have acknowledged, never inside a
//! transaction, never past a record still owed. The queue's bound counts a record from `emit`
//! until its turn at the head: a stalled sink stops the source, and memory stays within the
//! bounds, whatever the sinks' batches hold.
//!
//! A job reading a chunked snapshot (I174) gives each sink that takes parallel writes
//! (`Sink::parallel_writes`) `job.max_parallel` writers, a thread and a queue each: a record read
//! from a chunk goes to the writer of the reader that read it, any other to the one its key's hash
//! picks. A record is done once one writer of every sink has acknowledged it.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use akit_config::sync::OnError;

use crate::checkpoint::SaveError;
use crate::connector::{
    Ctx, LagFn, PositionsFn, Run as SourceRun, Sink, SourceLag, StartFn, Stopped, lock,
};
use crate::job::{ChunkRun, Progress, count_ranges, done_of, eta, lane_of};
use crate::record::{Op, Record};
use crate::runtime::Pipe;
use crate::value::{Field, Time, Value};

/// Where a crash hook may kill a pipeline (fit's `Point`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Point {
    /// After a record entered the queue.
    Emitted,
    /// After records were handed to the sinks.
    Dispatched,
    /// After a sink wrote a batch, before it is acknowledged.
    Written,
    /// After a sink's batch was acknowledged.
    Acknowledged,
    /// After the checkpoint's temporary file was written and synced, before it is renamed into
    /// place.
    CheckpointWritten,
    /// After the checkpoint was saved.
    CheckpointSaved,
}

impl Point {
    /// Every point, in the order a record passes them.
    pub const ALL: [Point; 6] = [
        Point::Emitted,
        Point::Dispatched,
        Point::Written,
        Point::Acknowledged,
        Point::CheckpointWritten,
        Point::CheckpointSaved,
    ];

    /// The point's name, as fit's: `emitted`, `checkpoint_saved`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Point::Emitted => "emitted",
            Point::Dispatched => "dispatched",
            Point::Written => "written",
            Point::Acknowledged => "acknowledged",
            Point::CheckpointWritten => "checkpoint_written",
            Point::CheckpointSaved => "checkpoint_saved",
        }
    }
}

/// A source record in flight, from `emit` until every sink has acknowledged every record it
/// became.
#[derive(Debug)]
struct Entry {
    /// The acknowledgements still owed; `None` until it is dispatched.
    left: Option<usize>,
    size: usize,
    pos: Option<String>,
    boundary: bool,
    /// `on_error` took one of what it became.
    failed: bool,
    /// A position-only record ([`Run::emit_position`](crate::Run::emit_position)), which counts
    /// as none.
    pos_only: bool,
    /// The record's commit time, for the status's lag (I195).
    commit: Option<Time>,
}

/// A record a sink is to write, and the number of the source record it came from.
#[derive(Debug, Clone)]
struct Item {
    rec: Arc<Record>,
    size: usize,
    seq: u64,
}

#[derive(Debug, Default)]
struct SinkQueue {
    items: VecDeque<Item>,
    bytes: u64,
    first: Option<Instant>,
}

#[derive(Debug, Default)]
struct State {
    in_records: usize,
    in_bytes: u64,
    /// The source records not dispatched yet, with the lane of the chunk's reader that read
    /// them (0 for none).
    queue: VecDeque<(u64, Arc<Record>, usize)>,
    src_done: bool,
    src_err: Option<String>,
    drained: bool,
    err: Option<String>,
    /// The sequence number of `pending`'s first entry, and the next one `emit` gives.
    base: u64,
    next: u64,
    /// The source's emits waiting for room, which only the oldest record's writes free.
    waiting: usize,
    pending: VecDeque<Entry>,
    from: Option<String>,
    mark: Option<String>,
    /// When the mark is a position-only record's, the position of the last record the sinks
    /// were handed before it, which a sink keeping the checkpoint holds (the checkpoint's
    /// `wrote`, fit's `run.wrote`).
    wrote: Option<String>,
    /// The mark not yet told to the source ([`Source::acknowledged`](crate::Source::acknowledged)).
    acked: Option<String>,
    dirty: bool,
    saved: bool,
    /// The writers' queues: one for each sink, or a job's `max_parallel` for a sink that takes
    /// parallel writes.
    writers: Vec<SinkQueue>,
    /// Records read, and those every sink acknowledged or on_error took.
    read: u64,
    done: u64,
    failed: u64,
    /// `done` and `failed` as of the mark, so that a checkpoint's counts are its position's.
    mark_done: u64,
    mark_failed: u64,
    /// The source ended and everything was written, which the last checkpoint of a job records.
    finishing: bool,
    /// `next` as [`emit_position`](RunState::emit_position) last saw it, and when it first saw
    /// it so (`None`: before any): a position-only record waits `checkpoint_interval` past it,
    /// so that `emit` need not read the clock for each record.
    quiet_seen: u64,
    quiet_since: Option<Instant>,
}

impl State {
    fn entry(&mut self, seq: u64) -> Option<&mut Entry> {
        let i = usize::try_from(seq.checked_sub(self.base)?).ok()?;
        self.pending.get_mut(i)
    }
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// The source ended and everything was written.
    Finished,
    /// It was asked to stop.
    Stopped,
    /// on_error stop, or a dead letter not written.
    Failed(String),
    /// The source failed.
    Retry(String),
    /// A crash hook killed it.
    Killed,
}

/// What a run's queue holds, for the status.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QueueStatus {
    /// Records read and not yet acknowledged by every sink.
    pub records: usize,
    /// Their bytes, as the queue reckons them.
    pub bytes: u64,
    /// Emits waiting for room.
    pub waiting: usize,
    /// Records read in the run.
    pub read: u64,
    /// Records every sink acknowledged in the run, those on_error took among them.
    pub acknowledged: u64,
    /// Records on_error took in the run.
    pub failed: u64,
}

pub(crate) struct RunState {
    p: Arc<Pipe>,
    ctx: Ctx,
    src_ctx: Ctx,
    killed: AtomicBool,
    save_mu: Mutex<()>,
    dl_mu: Mutex<()>,
    mu: Mutex<State>,
    /// Room in the queue, for `emit`.
    space: Condvar,
    /// Records to dispatch, for the dispatcher.
    wake: Condvar,
    /// Records to write, one for each writer.
    sink_cv: Vec<Condvar>,
    sinks: Vec<Arc<dyn Sink>>,
    /// Each sink's writers, and each writer's sink.
    groups: Vec<Vec<usize>>,
    writer_sink: Vec<usize>,
    pipeline: Arc<str>,
    /// The checkpoint's lineage as the run started, which its records carry to the sinks.
    lineage: Option<Arc<str>>,
    /// A job reading its snapshot in chunks.
    snapshot: bool,
    /// A job's records done and failed before the run, from its progress.
    prior_done: u64,
    prior_failed: u64,
    started: Instant,
}

impl RunState {
    pub(crate) fn new(p: &Arc<Pipe>) -> Arc<RunState> {
        let ctx = Ctx::new();
        let src_ctx = ctx.child();
        // A job reading a snapshot in chunks, which has no transactions and each key once,
        // writes with several writers where a sink takes them.
        let snapshot = p.has_chunks();
        let mut groups = Vec::new();
        let mut writer_sink = Vec::new();
        for (i, s) in p.modules.sinks.iter().enumerate() {
            let n = if snapshot && s.parallel_writes() {
                p.cfg.parallel()
            } else {
                1
            };
            let first = writer_sink.len();
            writer_sink.extend(std::iter::repeat_n(i, n));
            groups.push((first..writer_sink.len()).collect());
        }
        let n = writer_sink.len();
        let (prior_done, prior_failed) = p.progress(None, None, false).map_or((0, 0), |g| {
            let failed = u64::try_from(g.failed).unwrap_or(0);
            (
                u64::try_from(g.written).unwrap_or(0).saturating_add(failed),
                failed,
            )
        });
        let (lineage, wrote) = {
            let st = lock(&p.store);
            (
                st.lineage
                    .as_deref()
                    .filter(|l| !l.is_empty())
                    .map(Arc::from),
                st.wrote.clone(),
            )
        };
        let r = Arc::new(RunState {
            p: Arc::clone(p),
            ctx,
            src_ctx,
            killed: AtomicBool::new(false),
            snapshot,
            save_mu: Mutex::new(()),
            dl_mu: Mutex::new(()),
            mu: Mutex::new(State {
                writers: (0..n).map(|_| SinkQueue::default()).collect(),
                wrote,
                ..State::default()
            }),
            space: Condvar::new(),
            wake: Condvar::new(),
            sink_cv: (0..n).map(|_| Condvar::new()).collect(),
            sinks: p.modules.sinks.clone(),
            groups,
            writer_sink,
            pipeline: Arc::from(p.cfg.name.as_str()),
            lineage,
            prior_done,
            prior_failed,
            started: Instant::now(),
        });
        // A cancel wakes every wait of the run.
        for c in [&r.ctx, &r.src_ctx] {
            let weak = Arc::downgrade(&r);
            c.on_cancel(move || {
                if let Some(r) = weak.upgrade() {
                    r.notify_all();
                }
            });
        }
        r
    }

    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.mu)
    }

    fn notify_all(&self) {
        let _g = self.state();
        self.space.notify_all();
        self.wake.notify_all();
        for c in &self.sink_cv {
            c.notify_all();
        }
    }

    fn notify_sinks(&self) {
        for c in &self.sink_cv {
            c.notify_all();
        }
    }

    pub(crate) fn queue_status(&self) -> QueueStatus {
        let s = self.state();
        QueueStatus {
            records: s.in_records,
            bytes: s.in_bytes,
            waiting: s.waiting,
            read: s.read,
            acknowledged: s.done,
            failed: s.failed,
        }
    }

    /// Asks the crash hook at `pt`, and kills the run when it says so.
    fn crash(&self, pt: Point) -> bool {
        if let Some(h) = &self.p.opts.crash {
            if h(&self.p.cfg.name, pt) {
                self.kill();
                return true;
            }
        }
        self.killed.load(Ordering::Acquire)
    }

    /// Stops the run as `kill -9` would: nothing more is saved.
    fn kill(&self) {
        self.killed.store(true, Ordering::Release);
        self.ctx.cancel();
    }

    /// Stops the run for `err`: on_error stop, or a dead letter not written.
    fn fail(&self, err: String) {
        {
            let mut s = self.state();
            if s.err.is_none() {
                s.err = Some(err);
            }
        }
        self.ctx.cancel();
    }

    /// `Run::emit`: waits for room in the queue, then queues `rec`.
    fn emit(&self, rec: Record) -> Result<(), Stopped> {
        self.emit_lane(rec, 0)
    }

    /// [`emit`](RunState::emit) of a record a chunk's reader read, its lane the reader's (1 for
    /// the first), 0 for any other.
    fn emit_lane(&self, rec: Record, lane: usize) -> Result<(), Stopped> {
        let size = rec.size();
        let size64 = u64::try_from(size).unwrap_or(u64::MAX);
        let (lim_records, lim_bytes) = (self.p.cfg.records(), self.p.cfg.bytes());
        let mut s = self.state();
        // A pause holds the source here (I195, fit's `held`): what it read is still written.
        // A resume wakes this wait under the state's lock ([`RunState::wake_paused`]).
        while self.p.ctl.paused() {
            if self.src_ctx.is_done() {
                return Err(Stopped);
            }
            s = self.space.wait(s).unwrap_or_else(PoisonError::into_inner);
        }
        while s.in_records > 0
            && (s.in_records.saturating_add(1) > lim_records
                || s.in_bytes.saturating_add(size64) > lim_bytes)
        {
            if self.src_ctx.is_done() {
                return Err(Stopped);
            }
            s.waiting = s.waiting.saturating_add(1);
            self.notify_sinks();
            self.p.bump();
            s = self.space.wait(s).unwrap_or_else(PoisonError::into_inner);
            s.waiting = s.waiting.saturating_sub(1);
        }
        if self.src_ctx.is_done() {
            return Err(Stopped);
        }
        let seq = s.next;
        s.next = s.next.saturating_add(1);
        s.pending.push_back(Entry {
            left: None,
            size,
            pos: rec.position.clone(),
            boundary: rec.boundary(),
            failed: false,
            pos_only: rec.pos_only,
            commit: rec.commit_time,
        });
        if !rec.pos_only {
            s.read = s.read.saturating_add(1);
            self.p.ctl.meter.read(size64);
        }
        s.in_records = s.in_records.saturating_add(1);
        s.in_bytes = s.in_bytes.saturating_add(size64);
        s.queue.push_back((seq, Arc::new(rec), lane));
        drop(s);
        self.wake.notify_all();
        if self.crash(Point::Emitted) {
            return Err(Stopped);
        }
        Ok(())
    }

    /// `Run::emit_position` (fit's `run.emitPosition`): a position-only record of `pos()`, queued
    /// as `emit` queues a record, when no record was emitted for the checkpoint interval. That is
    /// counted from the first call that saw no record emitted since the call before, so that
    /// `emit` need not read the clock for every record: a source calls it often in a quiet
    /// stretch.
    fn emit_position(&self, pos: &mut dyn FnMut() -> String) -> Result<(), Stopped> {
        let now = Instant::now();
        let quiet = {
            let mut s = self.state();
            if s.next != s.quiet_seen {
                s.quiet_seen = s.next;
                s.quiet_since = Some(now);
            }
            s.quiet_since
                .map_or(Duration::MAX, |since| now.saturating_duration_since(since))
        };
        if quiet < self.p.cfg.interval() {
            return Ok(());
        }
        let pos = pos();
        self.emit(Record {
            position: (!pos.is_empty()).then_some(pos),
            pos_only: true,
            ..Record::default()
        })
    }

    /// Drops the acknowledged records at the head of the queue, freeing their room, and moves
    /// the mark to the last of them that ends a transaction.
    fn advance(&self, s: &mut State) {
        let mut freed = false;
        let (mut n, mut failed, mut commit) = (0u64, 0u64, None);
        while s.pending.front().is_some_and(|e| e.left == Some(0)) {
            let Some(e) = s.pending.pop_front() else {
                break;
            };
            s.base = s.base.saturating_add(1);
            s.in_records = s.in_records.saturating_sub(1);
            s.in_bytes = s
                .in_bytes
                .saturating_sub(u64::try_from(e.size).unwrap_or(0));
            freed = true;
            if e.pos_only {
                // The mark passes the records the source read and did not emit; the counts
                // stay those of the records.
                if e.pos.is_some() {
                    // The sinks hold the position of the last record they were handed, which
                    // the mark passes now.
                    if s.wrote.is_none() {
                        s.wrote = s.mark.clone().or_else(|| s.from.clone());
                    }
                    s.acked.clone_from(&e.pos);
                    s.mark = e.pos;
                    s.dirty = true;
                }
                continue;
            }
            s.done = s.done.saturating_add(1);
            n = n.saturating_add(1);
            if e.failed {
                s.failed = s.failed.saturating_add(1);
                failed = failed.saturating_add(1);
            }
            if e.commit.is_some() {
                commit = e.commit;
            }
            if e.boundary && e.pos.is_some() {
                s.acked.clone_from(&e.pos);
                s.mark = e.pos;
                s.wrote = None;
                s.dirty = true;
                s.mark_done = s.done;
                s.mark_failed = s.failed;
            }
        }
        if freed {
            self.space.notify_all();
        }
        if n > 0 {
            self.p.ctl.meter.passed(n, failed, commit);
        }
    }

    /// Wakes the source's emit a pause holds, under the state's lock so that the wake is not
    /// lost (I195).
    pub(crate) fn wake_paused(&self) {
        let _g = self.state();
        self.space.notify_all();
    }

    /// Records that a sink wrote `items`.
    fn ack(&self, items: &[Item]) {
        let mut s = self.state();
        for it in items {
            if let Some(e) = s.entry(it.seq) {
                e.left = e.left.map(|l| l.saturating_sub(1));
            }
        }
        self.advance(&mut s);
        drop(s);
        self.tell_acked();
    }

    /// Tells the source the mark [`advance`](Self::advance) last moved to, if it was not told
    /// yet (fit's `tellAcked`); the state's lock is not held. A job reading its snapshot in chunks
    /// tells nothing: its marks are the job's, not the source's.
    fn tell_acked(&self) {
        let pos = self.state().acked.take();
        if let Some(pos) = pos
            && !self.snapshot
            && !self.killed.load(Ordering::Acquire)
        {
            self.p.modules.source.acknowledged(&pos);
        }
    }

    /// Takes records from the queue, puts them through the transforms and hands what they
    /// become to every sink, until the source has ended and the queue is empty, or the run stops.
    fn dispatch(&self) {
        let mut transforms = lock(&self.p.modules.transforms);
        let names: Vec<&str> = self
            .p
            .cfg
            .transforms
            .iter()
            .map(akit_config::sync::Transform::name)
            .collect();
        // The run's stop reaches the transforms that wait on the network (embed).
        for t in transforms.iter_mut() {
            t.bind(&self.ctx);
        }
        let mut key_buf = String::new();
        loop {
            let mut s = self.state();
            while s.queue.is_empty() && !s.src_done {
                if self.ctx.is_done() {
                    return;
                }
                s = self.wake.wait(s).unwrap_or_else(PoisonError::into_inner);
            }
            if self.ctx.is_done() {
                return;
            }
            let batch: Vec<(u64, Arc<Record>, usize)> = s.queue.drain(..).collect();
            if batch.is_empty() {
                s.drained = true;
                drop(s);
                self.notify_sinks();
                return;
            }
            drop(s);
            // The transforms, in order, one at a time over every record held: each record one
            // makes goes through the next, a batch transform takes them all at once (I172).
            // Position-only records skip the transforms and the sinks: each is acknowledged in
            // its place among the others.
            let staged = crate::stages::run(
                &mut transforms,
                batch
                    .iter()
                    .filter(|(_, r, _)| !r.pos_only)
                    .map(|(_, r, _)| Arc::clone(r))
                    .collect(),
            );
            let mut made = staged.outs.into_iter().peekable();
            // `i` is the record's place among those the transforms took.
            let mut data = 0usize..;
            for (seq, rec, lane) in batch {
                if rec.pos_only {
                    let mut s = self.state();
                    if let Some(e) = s.entry(seq) {
                        e.left = Some(0);
                    }
                    self.advance(&mut s);
                    continue;
                }
                let Some(i) = data.next() else {
                    break;
                };
                let mut outs = Vec::new();
                while let Some((_, o)) = made.next_if(|(src, _)| *src == i) {
                    outs.push(o);
                }
                if let Some((t, e)) = staged.errs.get(i).cloned().flatten() {
                    let name = names.get(t).copied().unwrap_or_default();
                    self.p.log_err(&format!(
                        "transform {t} ({name}) failed a record of {}: {e}",
                        rec.namespace
                    ));
                    if !self.failed_on(seq, &rec, &e, &format!("transform {t} ({name})"), 1) {
                        return;
                    }
                    outs = Vec::new();
                }
                // The source's record let go, so that one no transform copied is named with its
                // pipeline in place, not copied for it (I171: a record copied once a chain).
                drop(rec);
                let n = self.groups.len();
                // The records of one source record share its origin; their places keep their IDs
                // apart (fit's `sub`).
                let several = outs.len() > 1;
                let items: Vec<Item> = outs
                    .into_iter()
                    .enumerate()
                    .map(|(j, mut o)| {
                        if o.pipeline.is_none() {
                            let m = Arc::make_mut(&mut o);
                            m.pipeline = Some(Arc::clone(&self.pipeline));
                            m.lineage.clone_from(&self.lineage);
                        }
                        let sub = if several {
                            u32::try_from(j).unwrap_or(u32::MAX)
                        } else {
                            0
                        };
                        if o.sub != sub {
                            Arc::make_mut(&mut o).sub = sub;
                        }
                        let size = o.size();
                        Item { rec: o, size, seq }
                    })
                    .collect();
                let mut s = self.state();
                let owed = items.len().saturating_mul(n);
                if let Some(e) = s.entry(seq) {
                    e.left = Some(owed);
                }
                let now = Instant::now();
                for g in &self.groups {
                    for it in &items {
                        // A chunk's record goes to its reader's writer, any other to its key's.
                        let w = match lane.checked_sub(1) {
                            Some(l) => l,
                            None => lane_of(&it.rec, seq, g.len(), &mut key_buf),
                        };
                        let Some(q) = g
                            .get(w.checked_rem(g.len()).unwrap_or(0))
                            .and_then(|w| s.writers.get_mut(*w))
                        else {
                            continue;
                        };
                        if q.items.is_empty() {
                            q.first = Some(now);
                        }
                        q.bytes = q
                            .bytes
                            .saturating_add(u64::try_from(it.size).unwrap_or(u64::MAX));
                        q.items.push_back(it.clone());
                    }
                }
                self.advance(&mut s);
            }
            self.tell_acked();
            self.notify_sinks();
            if self.crash(Point::Dispatched) {
                return;
            }
        }
    }

    /// Takes source record `seq`, `rec`, which failed at `at` after `attempts`, as on_error
    /// says: reports whether the run goes on past it.
    fn failed_on(&self, seq: u64, rec: &Record, err: &str, at: &str, attempts: usize) -> bool {
        let policy = self.p.cfg.on_error;
        if policy != OnError::Stop {
            if let Some(e) = self.state().entry(seq) {
                e.failed = true;
            }
        }
        match policy {
            OnError::Skip => {
                self.p.log_err(&format!(
                    "{at}: a record of {} is skipped after {attempts} attempts: {err}",
                    rec.namespace
                ));
                true
            }
            OnError::DeadLetter => self.dead_letter(rec, err, at, attempts),
            OnError::Stop => {
                self.fail(format!("{at}: {err}"));
                false
            }
        }
    }

    /// Writes `rec`, with `cause`, to the dead_letter sink, trying as often as a write is; when
    /// it cannot, the run fails.
    fn dead_letter(&self, rec: &Record, cause: &str, at: &str, attempts: usize) -> bool {
        let Some(dl) = self.p.modules.dead_letter.clone() else {
            self.fail(format!("{at}: {cause}"));
            return false;
        };
        let dl_name = self
            .p
            .cfg
            .dead_letter
            .as_ref()
            .map_or("", |d| d.name.as_str());
        let doc = rec
            .to_json()
            .unwrap_or_else(|e| Value::String(e.to_string()).to_json().unwrap_or_default());
        let letter = Arc::new(Record {
            source: rec.source.clone(),
            namespace: rec.namespace.clone(),
            op: Some(Op::Message),
            key: rec.key.clone(),
            commit_time: rec.commit_time,
            position: rec.position.clone(),
            after: Value::Map(vec![
                Field::new("error", Value::String(cause.to_owned())),
                Field::new("at", Value::String(at.to_owned())),
                Field::new(
                    "attempts",
                    Value::Int(i64::try_from(attempts).unwrap_or(i64::MAX)),
                ),
                Field::new("record", Value::Json(doc)),
            ]),
            pipeline: Some(Arc::clone(&self.pipeline)),
            ..Record::default()
        });
        let _g = lock(&self.dl_mu);
        let mut n = 1usize;
        loop {
            match dl.write(&self.ctx, std::slice::from_ref(&letter)) {
                Ok(()) => {
                    self.p.dead_letter_meter().written();
                    self.p.log_err(&format!(
                        "{at}: a record of {} failed after {attempts} attempts and is kept as a dead letter: {cause}",
                        rec.namespace
                    ));
                    return true;
                }
                Err(e) => {
                    if self.ctx.is_done() {
                        return false;
                    }
                    self.p.note_err(&format!("dead_letter sink {dl_name}: {e}"));
                    self.p.log_err(&format!(
                        "dead_letter sink {dl_name}: attempt {n} failed: {e}"
                    ));
                    if n >= self.p.cfg.attempts() {
                        self.p.dead_letter_meter().not_written();
                        self.fail(format!(
                            "dead_letter sink {dl_name}: {e}; the record had failed at {at}: {cause}"
                        ));
                        return false;
                    }
                    if !self.ctx.sleep(self.p.cfg.backoff(n)) {
                        return false;
                    }
                    n = n.saturating_add(1);
                }
            }
        }
    }

    /// Gathers writer `w`'s batches and writes them, until the source has ended and every
    /// record is written, or the run stops.
    fn sink_loop(&self, w: usize) {
        let Some(cfg) = self
            .writer_sink
            .get(w)
            .and_then(|i| self.p.cfg.sinks.get(*i))
        else {
            return;
        };
        let (max_records, max_bytes, wait) = (cfg.records(), cfg.bytes(), cfg.wait());
        let Some(cv) = self.sink_cv.get(w) else {
            return;
        };
        let i = w;
        loop {
            let mut s = self.state();
            loop {
                if self.ctx.is_done() {
                    return;
                }
                let base = s.base;
                let waiting = s.waiting;
                let drained = s.drained;
                let Some(q) = s.writers.get(i) else {
                    return;
                };
                // A batch not full is written at once when the source waits for room that its
                // first record holds.
                let full = q.items.len() >= max_records
                    || q.bytes >= max_bytes
                    || (waiting > 0 && q.items.front().is_some_and(|it| it.seq == base));
                let elapsed = q.first.map_or(Duration::ZERO, |f| f.elapsed());
                if full || (!q.items.is_empty() && (drained || elapsed >= wait)) {
                    break;
                }
                if q.items.is_empty() {
                    if drained {
                        return;
                    }
                    s = cv.wait(s).unwrap_or_else(PoisonError::into_inner);
                } else {
                    let left = wait.saturating_sub(elapsed);
                    s = cv
                        .wait_timeout(s, left)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                }
            }
            let Some(q) = s.writers.get_mut(i) else {
                return;
            };
            let mut n = 0usize;
            let mut size = 0u64;
            while let Some(it) = q.items.get(n) {
                let sz = u64::try_from(it.size).unwrap_or(u64::MAX);
                if n >= max_records || (n > 0 && size.saturating_add(sz) > max_bytes) {
                    break;
                }
                size = size.saturating_add(sz);
                n = n.saturating_add(1);
            }
            let batch: Vec<Item> = q.items.drain(..n).collect();
            q.bytes = q.bytes.saturating_sub(size);
            q.first = Some(Instant::now());
            drop(s);
            if !self.write(i, &batch) {
                return;
            }
        }
    }

    /// Writes a batch of writer `w`'s, again from the record that failed with a backoff, and
    /// takes a record still failing as on_error says. It reports whether the run goes on.
    fn write(&self, w: usize, batch: &[Item]) -> bool {
        let i = self.writer_sink.get(w).copied().unwrap_or(usize::MAX);
        let Some(sink) = self.sinks.get(i) else {
            return false;
        };
        let name = self.p.cfg.sinks.get(i).map_or("", |s| s.name.as_str());
        let recs: Vec<Arc<Record>> = batch.iter().map(|it| Arc::clone(&it.rec)).collect();
        let mut at = 0usize;
        let mut attempt = 0usize;
        while at < batch.len() {
            if self.ctx.is_done() {
                return false;
            }
            let res = sink.write(&self.ctx, recs.get(at..).unwrap_or_default());
            let meter = self.p.sink_meter(i);
            let bytes = |items: &[Item]| {
                items
                    .iter()
                    .map(|it| u64::try_from(it.size).unwrap_or(u64::MAX))
                    .fold(0u64, u64::saturating_add)
            };
            let mut err = match res {
                Ok(()) => {
                    if let Some(m) = meter {
                        let done = batch.get(at..).unwrap_or_default();
                        m.wrote(done.len(), bytes(done), false);
                    }
                    if self.crash(Point::Written) {
                        return false;
                    }
                    self.ack(batch.get(at..).unwrap_or_default());
                    return !self.crash(Point::Acknowledged);
                }
                Err(e) => e,
            };
            let left = batch.len().saturating_sub(at);
            if let Some(m) = meter {
                let ix = err.index.filter(|ix| *ix < left).unwrap_or(0);
                let done = batch.get(at..at.saturating_add(ix)).unwrap_or_default();
                m.wrote(done.len(), bytes(done), true);
            }
            if let Some(ix) = err.index.filter(|ix| *ix < left) {
                if ix > 0 {
                    self.ack(batch.get(at..at.saturating_add(ix)).unwrap_or_default());
                    at = at.saturating_add(ix);
                    attempt = 0;
                }
                err.index = None;
            }
            attempt = attempt.saturating_add(1);
            if self.ctx.is_done() {
                return false;
            }
            let msg = err.to_string();
            self.p.note_err(&format!("sink {name}: {msg}"));
            self.p
                .log_err(&format!("sink {name}: attempt {attempt} failed: {msg}"));
            if attempt < self.p.cfg.attempts() && !err.permanent {
                if !self.ctx.sleep(self.p.cfg.backoff(attempt)) {
                    return false;
                }
                if let Some(m) = meter {
                    m.retried();
                }
                continue;
            }
            let Some(it) = batch.get(at) else {
                return true;
            };
            if let Some(m) = meter {
                m.failed();
            }
            if !self.failed_on(it.seq, &it.rec, &msg, &format!("sink {name}"), attempt) {
                return false;
            }
            self.ack(std::slice::from_ref(it));
            at = at.saturating_add(1);
            attempt = 0;
        }
        true
    }

    /// The counts of the run, as of the mark: what a job's progress says.
    fn mark_state(&self) -> MarkState {
        let s = self.state();
        MarkState {
            pos: s.mark.clone(),
            done: s.mark_done,
            failed: s.mark_failed,
        }
    }

    /// The job's progress as of `at` (the mark, by default), from `prog`, the job's.
    pub(crate) fn progress_of(&self, mut prog: Progress, at: Option<MarkState>) -> Progress {
        let at = at.unwrap_or_else(|| self.mark_state());
        let read = self.state().read;
        let i = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
        let done = self.prior_done.saturating_add(at.done);
        let failed = self.prior_failed.saturating_add(at.failed);
        prog.read = i(self.prior_done.saturating_add(read));
        prog.written = i(done.saturating_sub(failed));
        prog.failed = i(failed);
        let secs = self.started.elapsed().as_secs_f64();
        #[allow(clippy::cast_precision_loss)]
        let rate = if secs > 0.0 {
            at.done as f64 / secs
        } else {
            0.0
        };
        prog.eta = if prog.rows > 0 {
            eta(prog.rows.saturating_sub(i(done)), rate)
        } else {
            String::new()
        };
        prog.chunks_done = 0;
        if !prog.chunks.is_empty() {
            if let Some(d) = at.pos.as_deref().and_then(done_of) {
                prog.chunks_done = count_ranges(&d);
            }
        }
        prog
    }

    /// Saves the mark when it moved, and a job's progress with it; the last of a job that
    /// finished, even when it did not move.
    fn checkpoint(&self) {
        let _g = lock(&self.save_mu);
        let (pos, at, finishing) = {
            let mut s = self.state();
            if (!s.dirty && !s.finishing) || self.killed.load(Ordering::Acquire) {
                return;
            }
            let at = MarkState {
                pos: s.mark.clone(),
                done: s.mark_done,
                failed: s.mark_failed,
            };
            let finishing = s.finishing;
            s.dirty = false;
            s.finishing = false;
            (
                s.mark.clone().or_else(|| s.from.clone()),
                at,
                (finishing, s.wrote.clone()),
            )
        };
        let (finishing, wrote) = finishing;
        let prog = self.p.progress(Some(self), Some(at), finishing);
        let crash = || {
            self.p
                .opts
                .crash
                .as_ref()
                .is_some_and(|h| h(&self.p.cfg.name, Point::CheckpointWritten))
        };
        let res = {
            let mut st = lock(&self.p.store);
            st.wrote = wrote;
            st.save(pos.as_deref(), prog.as_ref(), &crash)
        };
        match res {
            Err(SaveError::Crashed) => {
                self.kill();
                return;
            }
            _ if self.killed.load(Ordering::Acquire) => return,
            Err(SaveError::Io(e)) => {
                self.p.log_error(&format!("saving its checkpoint: {e}"));
                let mut s = self.state();
                s.dirty = true;
                s.finishing |= finishing;
                return;
            }
            Ok(()) => {}
        }
        self.state().saved = true;
        self.p.note_saved(pos.clone());
        if let Some(prog) = prog {
            self.p.set_job(prog);
        }
        if self.crash(Point::CheckpointSaved) {
            return;
        }
        // The source is told what is saved (fit's `Confirmer`): a slot lets its WAL go.
        if let Some(p) = pos.as_deref() {
            self.p.modules.source.confirm(p);
        }
    }

    /// `Run::save_start`: the source's start saved as the checkpoint, while the run has none and
    /// nothing is acknowledged, so that a run killed before its first checkpoint starts again
    /// from it (fit's `run.saveStart`).
    fn save_start(&self, pos: &str) -> Result<(), String> {
        let _g = lock(&self.save_mu);
        let has = {
            let s = self.state();
            s.from.is_some() || s.mark.is_some()
        };
        if self.killed.load(Ordering::Acquire) {
            return Err(Stopped.to_string());
        }
        if has {
            return Ok(());
        }
        let crash = || {
            self.p
                .opts
                .crash
                .as_ref()
                .is_some_and(|h| h(&self.p.cfg.name, Point::CheckpointWritten))
        };
        let res = {
            let mut st = lock(&self.p.store);
            st.wrote = None;
            st.save(Some(pos), None, &crash)
        };
        match res {
            Err(SaveError::Crashed) => {
                self.kill();
                return Err(Stopped.to_string());
            }
            Err(SaveError::Io(e)) => {
                return Err(format!("saving the source's start as the checkpoint: {e}"));
            }
            Ok(()) => {}
        }
        self.state().from = Some(pos.to_owned());
        self.p.note_saved(Some(pos.to_owned()));
        if self.crash(Point::CheckpointSaved) {
            return Err(Stopped.to_string());
        }
        Ok(())
    }

    /// Runs from `from` until it ends, and saves the checkpoint, unless it was killed.
    pub(crate) fn run(self: &Arc<RunState>, from: Option<String>) -> Outcome {
        let p = Arc::clone(&self.p);
        self.state().from.clone_from(&from);
        // The writers still writing; each says on the pipeline's events when it is done, as the
        // pipeline's stop does.
        let sinks_left = Arc::new(AtomicUsize::new(self.writer_sink.len()));
        let sink_done = |sl: &AtomicUsize, p: &Pipe| {
            sl.fetch_sub(1, Ordering::AcqRel);
            p.notify();
        };
        let mut handles = Vec::new();
        let mut spawn = |what: String, f: Box<dyn FnOnce() + Send>| match thread::Builder::new()
            .name(format!("akit-sync-{what}"))
            .spawn(f)
        {
            Ok(h) => {
                handles.push(h);
                true
            }
            Err(e) => {
                self.fail(format!("starting a thread: {e}"));
                false
            }
        };
        for (w, i) in self.writer_sink.iter().enumerate() {
            let r = Arc::clone(self);
            let sl = Arc::clone(&sinks_left);
            let k = self
                .groups
                .get(*i)
                .and_then(|g| g.iter().position(|x| *x == w))
                .unwrap_or(0);
            let started = spawn(
                format!("sink-{i}.{k}"),
                Box::new(move || {
                    r.sink_loop(w);
                    sink_done(&sl, &r.p);
                }),
            );
            if !started {
                sink_done(&sinks_left, &p);
            }
        }
        {
            let r = Arc::clone(self);
            let once = p.cfg.once();
            spawn(
                "source".into(),
                Box::new(move || {
                    let emit = |rec: Record| r.emit(rec);
                    let from = r.state().from.clone();
                    let plan = r.p.job_chunks();
                    let chunker = r.p.modules.source.chunker().filter(|_| once);
                    let res = match chunker {
                        // A job whose source split its snapshot reads the chunks.
                        Some(c) if !plan.is_empty() => {
                            let emit_lane = |rec: Record, lane: usize| r.emit_lane(rec, lane);
                            ChunkRun::new(c, &plan, from.as_deref(), &emit_lane)
                                .and_then(|cr| cr.run(&r.src_ctx, r.p.cfg.parallel()))
                        }
                        _ => {
                            let save_start = |pos: &str| r.save_start(pos);
                            let save_start: &StartFn<'_> = &save_start;
                            let positions = |pos: &mut dyn FnMut() -> String| r.emit_position(pos);
                            let positions: &PositionsFn<'_> = &positions;
                            let lag = |l: SourceLag| r.p.set_lag(l);
                            let lag: &LagFn<'_> = &lag;
                            let run = SourceRun {
                                from,
                                once,
                                pipeline: &r.p.cfg.name,
                                emit: &emit,
                                // A job has no start to save: fit's `run.Start`.
                                start: (!once).then_some(save_start),
                                positions: Some(positions),
                                lag: Some(lag),
                            };
                            r.p.modules.source.run(&r.src_ctx, &run)
                        }
                    };
                    let mut s = r.state();
                    s.src_done = true;
                    if let Err(e) = res {
                        if !r.src_ctx.is_done() {
                            s.src_err = Some(e);
                        }
                    }
                    drop(s);
                    r.wake.notify_all();
                }),
            );
        }
        {
            let r = Arc::clone(self);
            spawn("dispatch".into(), Box::new(move || r.dispatch()));
        }
        {
            let r = Arc::clone(self);
            let every = p.cfg.interval();
            spawn(
                "checkpoint".into(),
                Box::new(move || {
                    while r.ctx.sleep(every) {
                        r.checkpoint();
                    }
                }),
            );
        }
        // Until the sinks are done, or the pipeline is stopped: then the source stops, and the
        // sinks write what they hold until the stop's deadline.
        let left = || sinks_left.load(Ordering::Acquire);
        let mut stopped = false;
        p.wait_until(None, || left() == 0 || p.stopping.is_done());
        if left() > 0 {
            stopped = true;
            self.src_ctx.cancel();
            if !p.wait_until(Some(p.deadline()), || left() == 0) {
                self.ctx.cancel();
                p.wait_until(None, || left() == 0);
            }
        }
        self.ctx.cancel();
        for h in handles {
            let _ = h.join();
        }
        if self.killed.load(Ordering::Acquire) {
            return Outcome::Killed;
        }
        {
            let mut s = self.state();
            s.finishing =
                p.cfg.once() && !stopped && s.err.is_none() && s.src_err.is_none() && s.drained;
        }
        // The last checkpoint, when the mark moved since, or a job finished.
        self.checkpoint();
        if self.killed.load(Ordering::Acquire) {
            return Outcome::Killed;
        }
        let s = self.state();
        if let Some(e) = &s.err {
            return Outcome::Failed(e.clone());
        }
        if let Some(e) = &s.src_err {
            return Outcome::Retry(e.clone());
        }
        if stopped || !s.drained {
            return Outcome::Stopped;
        }
        Outcome::Finished
    }

    pub(crate) fn saved(&self) -> bool {
        self.state().saved
    }
}

/// A run's mark and the records done and failed up to it, in the run, taken together, so that a
/// checkpoint's counts are its position's (fit's `markState`).
#[derive(Debug, Clone, Default)]
pub(crate) struct MarkState {
    pos: Option<String>,
    done: u64,
    failed: u64,
}
