//! The runtime (fit's `sync/runtime.go`): the pipelines a config sets, each run by a thread of
//! its own, again after its source fails, and moved to each config applied: a reload starts the
//! pipelines added, stops those removed and restarts only those whose settings changed, each
//! stopped pipeline writing what it holds and its checkpoint first, within the stop timeout.
//!
//! A pipeline of mode `once` is a job (I174, fit's I167): its progress is kept in the
//! checkpoint, a finished job is not run again until its schedule's next time (or
//! [`run_pipeline`]) starts a new one, and a job interrupted goes on at once.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use akit_config::sync::cron::Schedule;
use akit_config::sync::{
    Pipeline, SinkModule, Source as SourceRef, Sync as SyncConfig, Transform as TransformRef,
};
use akit_config::{Error, Errors};
use akit_observe::Zone;
use akit_observe::logger::{Level, Logger};

use crate::checkpoint::{SaveError, Store, new_lineage};
use crate::connector::{
    Chunk, Ctx, MAX_CHUNKS, Registry, SINKS, SOURCES, Sink, Source, SourceLag, TRANSFORMS,
    Transform, lock,
};
use crate::job::{Clock, JobState, Progress, SystemClock, time_of};
use crate::pipeline::{MarkState, Outcome, Point, QueueStatus, RunState};
use crate::testconn::{Generate, Memory, Stdout};
use crate::value::Time;

mod control;
mod metrics;
mod replay;

pub use control::{
    CtlError, DEFAULT_DRY_RUN_RECORDS, DEFAULT_DRY_RUN_TIMEOUT, DryRun, DryRunOptions,
    DryRunRecord, MAX_DRY_RUN_BYTES, MAX_DRY_RUN_RECORDS, MAX_DRY_RUN_TIMEOUT, TEST_TIMEOUT,
    TestResult, dry_run_pipeline, parse_pipeline, passed, test_pipeline,
};
pub(crate) use metrics::append_store;
pub use metrics::{DeadLetterStatus, SinkStatus};
pub use replay::{Replay, ReplayFailure};

/// A crash hook, for tests: asked at each [`Point`] of each pipeline, by its name; true kills
/// the pipeline there, as `kill -9` would: it writes and saves nothing more, its checkpoint
/// included, and is not restarted.
pub type CrashHook = Arc<dyn Fn(&str, Point) -> bool + Send + Sync>;

/// Where the pipelines say what they do: a level and a line.
pub type LogFn = Arc<dyn Fn(Level, &str) + Send + Sync>;

/// How long a stopped pipeline may take to write what it holds, by default.
pub const DEFAULT_STOP_TIMEOUT: Duration = Duration::from_secs(30);

/// A [`Runtime`]'s options.
#[derive(Clone, Default)]
pub struct Options {
    /// The modules beyond the config's own.
    pub registry: Registry,
    /// How long a pipeline stopped by a reload may take to write what it holds and its
    /// checkpoint: [`DEFAULT_STOP_TIMEOUT`] when zero.
    pub stop_timeout: Duration,
    /// The crash hook, for tests.
    pub crash: Option<CrashHook>,
    /// Where the pipelines' lines go: akit's log's `sync` logger when `None`.
    pub log: Option<LogFn>,
    /// The time jobs' schedules go by: the system's when `None` (I174); tests give a fake one.
    pub clock: Option<Arc<dyn Clock>>,
    /// When above 0, how many times in a row a source may fail before its pipeline stops,
    /// rather than restarting for ever (fit's `SourceAttempts`, `akit sync run`'s).
    pub source_attempts: usize,
}

impl std::fmt::Debug for Options {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Options")
            .field("registry", &self.registry)
            .field("stop_timeout", &self.stop_timeout)
            .field("source_attempts", &self.source_attempts)
            .finish_non_exhaustive()
    }
}

/// A pipeline's modules, loaded.
pub(crate) struct Modules {
    pub(crate) source: Arc<dyn Source>,
    pub(crate) transforms: Mutex<Vec<Box<dyn Transform>>>,
    pub(crate) sinks: Vec<Arc<dyn Sink>>,
    pub(crate) dead_letter: Option<Arc<dyn Sink>>,
    /// The `dead_letter` sink when it is `dead_letters`, whose letters can be listed, replayed
    /// and dropped (I196).
    pub(crate) dead_letters: Option<Arc<crate::deadletters::DeadLetters>>,
    /// A job's schedule and its time zone, loaded.
    pub(crate) schedule: Option<(Schedule, Zone)>,
}

fn no_module(name: &str, ns: &str) -> String {
    format!("no module {name:?} in {ns}")
}

/// Loads `p`'s modules, `at` its path in the config; its sinks only when `with_sinks` (a dry
/// run loads none).
fn load(
    p: &Pipeline,
    reg: &Registry,
    at: &str,
    with_sinks: bool,
) -> Result<Modules, Vec<(String, String)>> {
    let mut errs: Vec<(String, String)> = Vec::new();
    let source: Option<Arc<dyn Source>> = match &p.source {
        SourceRef::Generate(g) => Some(Arc::new(Generate::of(g))),
        SourceRef::Wasm(w) => crate::wasm::WasmSource::new(w, reg.engine_of())
            .map(|s| Arc::new(s) as Arc<dyn Source>)
            .map_err(|e| errs.push((format!("{at}.source.params.path"), e)))
            .ok(),
        // A module of the registry: one whose params the config keeps (`Module`), or one of a
        // connector crate's, whose params it reads (`File`, I173).
        other => match reg.new_source(other.name()) {
            None => {
                errs.push((
                    format!("{at}.source.module"),
                    no_module(other.name(), SOURCES),
                ));
                None
            }
            Some(f) => f(other, reg)
                .map_err(|e| errs.push((format!("{at}.source.params"), e)))
                .ok(),
        },
    };
    let mut transforms = Vec::new();
    for (i, t) in p.transforms.iter().enumerate() {
        if let TransformRef::Wasm(w) = t {
            match crate::wasm::WasmTransform::new(w) {
                Ok(t) => transforms.push(Box::new(t) as Box<dyn Transform>),
                Err(e) => errs.push((format!("{at}.transforms[{i}].params.path"), e)),
            }
            continue;
        }
        if let Some(built) = crate::transform::build(t) {
            match built {
                Ok(t) => transforms.push(t),
                Err((path, e)) => errs.push((format!("{at}.transforms[{i}].{path}"), e)),
            }
            continue;
        }
        match reg.new_transform(t.name()) {
            None => errs.push((
                format!("{at}.transforms[{i}].module"),
                no_module(t.name(), TRANSFORMS),
            )),
            Some(f) => match f(t, reg) {
                Ok(t) => transforms.push(t),
                Err(e) => errs.push((format!("{at}.transforms[{i}].params"), e)),
            },
        }
    }
    let mut sink = |s: &SinkModule, path: String| -> Option<Arc<dyn Sink>> {
        match s {
            SinkModule::Memory(m) => Some(Arc::new(Memory::of(m))),
            SinkModule::Stdout => Some(Arc::new(Stdout)),
            SinkModule::Wasm(w) => crate::wasm::WasmSink::new(w, reg.engine_of())
                .map(|s| Arc::new(s) as Arc<dyn Sink>)
                .map_err(|e| errs.push((format!("{path}.params.path"), e)))
                .ok(),
            other => match reg.new_sink(other.name()) {
                None => {
                    errs.push((format!("{path}.module"), no_module(other.name(), SINKS)));
                    None
                }
                Some(f) => f(other, reg)
                    .map_err(|e| errs.push((format!("{path}.params"), e)))
                    .ok(),
            },
        }
    };
    let mut sinks = Vec::new();
    let mut dead_letter = None;
    let mut dead_letters = None;
    if with_sinks {
        for (i, s) in p.sinks.iter().enumerate() {
            if let Some(k) = sink(&s.sink, format!("{at}.sinks[{i}].sink")) {
                sinks.push(k);
            }
        }
        dead_letter = p.dead_letter.as_ref().and_then(|d| match &d.sink {
            SinkModule::DeadLetters(c) => {
                let dl = Arc::new(crate::deadletters::DeadLetters::new(c));
                dead_letters = Some(Arc::clone(&dl));
                Some(dl as Arc<dyn Sink>)
            }
            other => sink(other, format!("{at}.dead_letter.sink")),
        });
    }
    // A job's schedule, in its zone, loaded here, on the control plane: it reads files.
    let schedule = match p.schedule() {
        Ok(None) => None,
        Ok(Some((s, tz))) => match Zone::load(tz) {
            Ok(z) => Some((s, z)),
            Err(_) => {
                errs.push((
                    format!("{at}.job.time_zone"),
                    format!("{tz:?} is not a time zone: an IANA name, as Asia/Shanghai, or Local"),
                ));
                None
            }
        },
        Err(e) => {
            errs.push((format!("{at}.job.schedule"), e));
            None
        }
    };
    match source {
        Some(source) if errs.is_empty() => Ok(Modules {
            source,
            transforms: Mutex::new(transforms),
            sinks,
            dead_letter,
            dead_letters,
            schedule,
        }),
        _ => Err(errs),
    }
}

/// Loads every module `s` names with `reg`, which checks their params, and lets them go: what
/// `akit validate` checks of `sync` beyond the config.
///
/// # Errors
///
/// Each module that does not load, at its path.
pub fn check(s: Option<&SyncConfig>, reg: &Registry) -> Result<(), Errors> {
    let Some(s) = s else { return Ok(()) };
    let mut errs = Vec::new();
    for (i, p) in s.pipelines.iter().enumerate() {
        if let Err(e) = load(p, reg, &format!("sync.pipelines[{i}]"), true) {
            errs.extend(e.into_iter().map(|(path, msg)| Error {
                file: None,
                path,
                line: 0,
                col: 0,
                msg,
            }));
        }
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(Errors(errs))
    }
}

/// A pipeline's state, as the role's status shows it, and the Admin API's `GET
/// /sync/pipelines` (I195, fit's I188): [`append_json`](Status::append_json) writes it as fit's.
#[derive(Debug, Clone, PartialEq)]
pub struct Status {
    /// The pipeline's name.
    pub name: String,
    /// `starting`, `running`, `paused` (running, its source held by
    /// [`Runtime::pause`]), `retrying` (its source failed, or its checkpoint cannot be read,
    /// and it starts again after a backoff), `finished` (its source ended, all written),
    /// `stopped` (on_error stop, a dead letter not written, or a source failing past
    /// `source_attempts`), `scheduled` (a job waiting for its schedule's next time) or `killed`
    /// (by a crash hook).
    pub state: &'static str,
    /// [`Runtime::pause`] holds its source, whatever the state.
    pub paused: bool,
    /// The last error, if any.
    pub error: Option<String>,
    /// When the last error came.
    pub error_at: Option<Time>,
    /// The errors since the pipeline started: failed writes (each attempt), records a transform
    /// failed, dead letters not written, the source's failures.
    pub errors: u64,
    /// The position last saved, or the one the pipeline started from.
    pub checkpoint: Option<String>,
    /// The queue of the current run, or of the last one once it ended, and what it counted.
    pub queue: QueueStatus,
    /// The queue's bounds.
    pub max_records: usize,
    /// The queue's bounds in bytes.
    pub max_bytes: u64,
    /// A job's progress, live while it runs; `None` for a stream (I174).
    pub job: Option<Progress>,
    /// When a scheduled job starts next, while it waits (`scheduled`).
    pub next: Option<Time>,
    /// How far behind its server's head the source last said it is
    /// ([`Run::report_lag`](crate::Run::report_lag)); `None` until it says (fit's `source_lag`).
    pub source_lag: Option<SourceLag>,
    /// The source's records read since the runtime started the pipeline; records read again
    /// after a restart count again.
    pub read: u64,
    /// Their bytes, as the queue reckons them.
    pub read_bytes: u64,
    /// The records every sink acknowledged, those on_error took among them.
    pub acknowledged: u64,
    /// The records on_error took.
    pub failed: u64,
    /// The records acknowledged a second, over the last ten seconds.
    pub throughput: f64,
    /// The commit time of the last record acknowledged that has one; `None` when the records
    /// carry none.
    pub last_commit: Option<Time>,
    /// How long after its commit time that record was acknowledged, in seconds.
    pub lag_seconds: f64,
    /// What each sink did, in the config's order (I196).
    pub sinks: Vec<SinkStatus>,
    /// What became of the dead letters, with a `dead_letter` sink (I196).
    pub dead_letters: Option<DeadLetterStatus>,
}

#[derive(Default)]
struct PipeStatus {
    state: &'static str,
    error: Option<String>,
    error_at: Option<Time>,
    errors: u64,
    saved: Option<String>,
    /// The run under way; it holds the pipe, so it is let go once it ends.
    cur: Option<Arc<RunState>>,
    /// The queue of the last run, once it ended.
    last: QueueStatus,
}

/// What a runtime's waiters wait on: bumped at each change of a pipeline's status.
#[derive(Default)]
struct Events {
    m: Mutex<u64>,
    cv: Condvar,
}

impl Events {
    fn bump(&self) {
        let mut g = lock(&self.m);
        *g = g.wrapping_add(1);
        self.cv.notify_all();
    }
}

/// A pipeline as the config sets it, and what runs it.
pub(crate) struct Pipe {
    /// Which start of a pipeline this is.
    id: u64,
    pub(crate) cfg: Pipeline,
    dir: String,
    pub(crate) opts: Options,
    /// Shared with the pipe a control restarts it as ([`Pipe::again`]).
    pub(crate) modules: Arc<Modules>,
    pub(crate) store: Mutex<Store>,
    /// Done once the pipeline is to stop.
    pub(crate) stopping: Ctx,
    deadline: Mutex<Option<Instant>>,
    /// The pipeline's own events: a sink done, the stop.
    events: (Mutex<()>, Condvar),
    status: Mutex<PipeStatus>,
    rt_events: Arc<Events>,
    /// The job's progress, and its schedule's next time.
    job: Mutex<JobState>,
    /// [`run_pipeline`]'s: a job runs now, anew when it had finished, and once, whatever its
    /// schedule.
    one_run: bool,
    /// The source's last [`SourceLag`], kept across its runs (fit's `meter.lag`).
    lag: Mutex<Option<SourceLag>>,
    /// A control's restart (I195, fit's `force`): a job runs at once, anew when it had finished,
    /// and then by its schedule.
    force: bool,
    /// The pause and the counts, shared with the pipe a control restarts it as.
    pub(crate) ctl: Arc<control::Shared>,
    /// The error lines held back (I196).
    err_log: Mutex<metrics::ErrLog>,
}

impl Pipe {
    fn new(
        dir: &str,
        cfg: &Pipeline,
        opts: &Options,
        modules: Modules,
        ev: &Arc<Events>,
        one_run: bool,
    ) -> Arc<Pipe> {
        static IDS: AtomicU64 = AtomicU64::new(1);
        Pipe::make(
            IDS.fetch_add(1, Ordering::Relaxed),
            (dir, cfg, opts),
            Arc::new(modules),
            ev,
            (one_run, false),
            Arc::new(control::Shared::new(cfg.sinks.len())),
        )
    }

    /// The pipe `old` runs again as, after a control stopped it (I195): its modules, pause,
    /// counts, errors and lag carried over; `force` as [`Pipe::force`].
    fn again(old: &Pipe, force: bool) -> Arc<Pipe> {
        let p = Pipe::make(
            old.id,
            (&old.dir, &old.cfg, &old.opts),
            Arc::clone(&old.modules),
            &old.rt_events,
            (old.one_run, force),
            Arc::clone(&old.ctl),
        );
        {
            let o = lock(&old.status);
            let mut s = lock(&p.status);
            s.error.clone_from(&o.error);
            s.error_at = o.error_at;
            s.errors = o.errors;
            s.saved.clone_from(&o.saved);
            s.last = o.last;
        }
        lock(&p.lag).clone_from(&lock(&old.lag));
        p
    }

    fn make(
        id: u64,
        (dir, cfg, opts): (&str, &Pipeline, &Options),
        modules: Arc<Modules>,
        ev: &Arc<Events>,
        (one_run, force): (bool, bool),
        ctl: Arc<control::Shared>,
    ) -> Arc<Pipe> {
        // The dead letters' file is the pipeline's, under state_dir.
        if let Some(dl) = &modules.dead_letters {
            dl.bind(dir, &cfg.name);
        }
        let p = Arc::new(Pipe {
            id,
            cfg: cfg.clone(),
            dir: dir.to_owned(),
            opts: opts.clone(),
            modules,
            store: Mutex::new(Store::new(dir, &cfg.name)),
            stopping: Ctx::new(),
            deadline: Mutex::new(None),
            events: (Mutex::new(()), Condvar::new()),
            status: Mutex::new(PipeStatus {
                state: "starting",
                ..PipeStatus::default()
            }),
            rt_events: Arc::clone(ev),
            job: Mutex::new(JobState::default()),
            lag: Mutex::new(None),
            one_run,
            force,
            ctl,
            err_log: Mutex::new(metrics::ErrLog::default()),
        });
        let weak = Arc::downgrade(&p);
        p.stopping.on_cancel(move || {
            if let Some(p) = weak.upgrade() {
                p.notify();
            }
        });
        p
    }

    /// Wakes the pipeline's waits.
    pub(crate) fn notify(&self) {
        let _g = lock(&self.events.0);
        self.events.1.notify_all();
    }

    /// Waits until `cond`, or `until` passes, and reports whether `cond` holds.
    pub(crate) fn wait_until(&self, until: Option<Instant>, cond: impl Fn() -> bool) -> bool {
        let mut g = lock(&self.events.0);
        loop {
            if cond() {
                return true;
            }
            match until {
                None => {
                    g = self
                        .events
                        .1
                        .wait(g)
                        .unwrap_or_else(PoisonError::into_inner);
                }
                Some(u) => {
                    let left = u.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return false;
                    }
                    g = self
                        .events
                        .1
                        .wait_timeout(g, left)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                }
            }
        }
    }

    /// When a stopped pipeline's sinks must be done.
    pub(crate) fn deadline(&self) -> Instant {
        lock(&self.deadline).unwrap_or_else(Instant::now)
    }

    pub(crate) fn log(&self, level: Level, msg: &str) {
        let line = format!("pipeline {}: {msg}", self.cfg.name);
        match &self.opts.log {
            Some(f) => f(level, &line),
            None => akit_observe::logger::log(Logger::Sync, level, format_args!("{line}")),
        }
    }

    pub(crate) fn log_error(&self, msg: &str) {
        self.log(Level::Error, msg);
    }

    /// Counts an error, and keeps it as the last.
    pub(crate) fn note_err(&self, msg: &str) {
        {
            let mut s = lock(&self.status);
            s.errors = s.errors.saturating_add(1);
            s.error = Some(msg.to_owned());
            s.error_at = Some(Time::now());
        }
        self.rt_events.bump();
    }

    /// Keeps how far behind its server's head the source is (fit's `meter.setLag`).
    pub(crate) fn set_lag(&self, l: SourceLag) {
        *lock(&self.lag) = Some(l);
    }

    pub(crate) fn note_saved(&self, pos: Option<String>) {
        lock(&self.status).saved = pos;
        self.rt_events.bump();
    }

    /// Tells the runtime's waiters something changed.
    pub(crate) fn bump(&self) {
        self.rt_events.bump();
    }

    fn set_state(&self, state: &'static str, err: Option<&str>) {
        {
            let mut s = lock(&self.status);
            s.state = state;
            if let Some(e) = err {
                s.error = Some(e.to_owned());
                s.error_at = Some(Time::now());
            }
        }
        self.rt_events.bump();
    }

    fn status(&self) -> Status {
        let (cur, mut st) = {
            let s = lock(&self.status);
            (
                s.cur.clone(),
                Status {
                    name: self.cfg.name.clone(),
                    state: s.state,
                    paused: false,
                    error: s.error.clone(),
                    error_at: s.error_at,
                    errors: s.errors,
                    checkpoint: s.saved.clone(),
                    queue: s.cur.as_ref().map_or(s.last, |r| r.queue_status()),
                    max_records: self.cfg.records(),
                    max_bytes: self.cfg.bytes(),
                    job: None,
                    next: None,
                    source_lag: lock(&self.lag).clone(),
                    read: 0,
                    read_bytes: 0,
                    acknowledged: 0,
                    failed: 0,
                    throughput: 0.0,
                    last_commit: None,
                    lag_seconds: 0.0,
                    sinks: Vec::new(),
                    dead_letters: None,
                },
            )
        };
        self.ctl.fill(&mut st);
        self.fill_metrics(&mut st);
        st.job = self.progress(cur.as_deref(), None, false);
        if st.state == "scheduled" {
            st.next = lock(&self.job).next;
        }
        st
    }

    /// Whether the job's plan splits its snapshot in chunks.
    pub(crate) fn has_chunks(&self) -> bool {
        lock(&self.job)
            .progress
            .as_ref()
            .is_some_and(|p| !p.chunks.is_empty())
    }

    /// The job's plan.
    pub(crate) fn job_chunks(&self) -> Vec<Chunk> {
        lock(&self.job)
            .progress
            .as_ref()
            .map(|p| p.chunks.clone())
            .unwrap_or_default()
    }

    /// Keeps `prog` as the job's progress, saved.
    pub(crate) fn set_job(&self, prog: Progress) {
        lock(&self.job).progress = Some(prog);
    }

    fn clock(&self) -> Arc<dyn Clock> {
        self.opts
            .clock
            .clone()
            .unwrap_or_else(|| Arc::new(SystemClock))
    }

    /// The job's progress as of now, or of `r`, the run under way, at `at` (its mark when
    /// `None`), finished when `finished` is true; `None` for a pipeline that is not a job.
    pub(crate) fn progress(
        &self,
        r: Option<&RunState>,
        at: Option<MarkState>,
        finished: bool,
    ) -> Option<Progress> {
        let prog = lock(&self.job).progress.clone()?;
        let Some(r) = r else { return Some(prog) };
        let mut prog = r.progress_of(prog, at);
        if finished {
            prog.finished = Some(time_of(self.clock().now()));
            prog.eta = String::new();
            prog.chunks_done = prog.chunks.len();
        }
        Some(prog)
    }

    /// Loads the checkpoint for a run, and the job's progress for a pipeline of mode `once`: a
    /// finished job's next run is a new job when `again` is true, and [`Start::Done`]
    /// otherwise. A new job of a source that splits its snapshot starts from its start; one of
    /// any other source from where the last ended, so that a file or a cursor copies what is
    /// new (fit's `pipe.start`). Where the run starts is then the sinks' when they keep the
    /// checkpoint ([`sink_checkpoint`](Pipe::sink_checkpoint)), save for a job in chunks.
    fn start(&self, again: bool) -> Result<Option<String>, Start> {
        let l = lock(&self.store).load().map_err(Start::Err)?;
        let (mut from, mut prog, found) = (l.position, l.job, l.found);
        if !self.cfg.once() {
            return self.sink_checkpoint(from, found);
        }
        if prog.as_ref().is_some_and(|p| p.finished.is_some()) {
            if !again {
                // The status shows the finished job's progress.
                lock(&self.job).progress = prog;
                return Err(Start::Done(from));
            }
            if prog.as_ref().is_some_and(|p| !p.chunks.is_empty()) {
                from = None;
            }
            prog = None;
        }
        let prog = match prog {
            Some(p) => p,
            None => {
                let mut p = Progress {
                    started: time_of(self.clock().now()),
                    ..Progress::default()
                };
                // A new job of a Chunker plans its chunks now, so that the run knows it reads
                // a snapshot. A job begun before its source was split goes on unsplit.
                if let Some(c) = self.modules.source.chunker().filter(|_| from.is_none()) {
                    let ctx = self.stopping.child();
                    let plan = c.chunks(&ctx);
                    ctx.cancel();
                    let plan = plan.map_err(|e| Start::Err(format!("planning the chunks: {e}")))?;
                    if plan.len() > MAX_CHUNKS {
                        return Err(Start::Err(format!(
                            "the source planned {} chunks, past the {MAX_CHUNKS} allowed",
                            plan.len()
                        )));
                    }
                    p.rows = plan.iter().fold(0i64, |n, c| n.saturating_add(c.rows));
                    p.chunks = plan;
                }
                // The new job is saved at once, its plan with it, so that one interrupted
                // before its first checkpoint is known to be. One from the source's start is
                // of a lineage of its own.
                let mut store = lock(&self.store);
                if from.is_none() {
                    store.lineage = Some(new_lineage());
                    store.wrote = None;
                }
                let crash = || {
                    self.opts
                        .crash
                        .as_ref()
                        .is_some_and(|h| h(&self.cfg.name, Point::CheckpointWritten))
                };
                match store.save(from.as_deref(), Some(&p), &crash) {
                    Ok(()) => {}
                    Err(SaveError::Crashed) => return Err(Start::Crashed),
                    Err(SaveError::Io(e)) => {
                        return Err(Start::Err(format!("saving the job's start: {e}")));
                    }
                }
                p
            }
        };
        let chunked = !prog.chunks.is_empty();
        lock(&self.job).progress = Some(prog);
        if chunked {
            return Ok(from);
        }
        self.sink_checkpoint(from, true)
    }

    /// Saves `from` as the checkpoint now, the job's progress with it, as a run's start.
    fn save_now(&self, from: Option<&str>) -> Result<(), Start> {
        let prog = lock(&self.job).progress.clone();
        let crash = || {
            self.opts
                .crash
                .as_ref()
                .is_some_and(|h| h(&self.cfg.name, Point::CheckpointWritten))
        };
        match lock(&self.store).save(from, prog.as_ref(), &crash) {
            Ok(()) => Ok(()),
            Err(SaveError::Crashed) => Err(Start::Crashed),
            Err(SaveError::Io(e)) => Err(Start::Err(format!("saving its checkpoint: {e}"))),
        }
    }

    /// Gives a stream's checkpoint a lineage when it has none and no position, as when it
    /// starts anew, and saves it at once, so that the sinks' names made with it
    /// ([`Record::lineage`](crate::Record::lineage)) are the same after a restart. A checkpoint
    /// of a position and no lineage, saved by an akit or fit before lineages, keeps none, so that
    /// the names its sinks gave the records stay the same (fit's `mintLineage`).
    fn mint_lineage(&self, from: Option<String>) -> Result<Option<String>, Start> {
        {
            let mut st = lock(&self.store);
            if st.lineage.as_ref().is_some_and(|l| !l.is_empty()) || from.is_some() {
                return Ok(from);
            }
            st.lineage = Some(new_lineage());
            st.wrote = None;
        }
        self.save_now(None)?;
        Ok(from)
    }

    /// Where a run starts, `from` being the file's position (`found`: there is a file): the
    /// sinks' when every sink keeps the checkpoint, at the same position and of the file's
    /// lineage, or, with no file at all, of a lineage they share. It gives the sinks the lineage
    /// they write from then on, the file's, or a new one when the file has none (fit's
    /// `sinkCheckpoint`, its I191).
    fn sink_checkpoint(&self, from: Option<String>, found: bool) -> Result<Option<String>, Start> {
        if !self.modules.sinks.iter().any(|s| s.keeps_checkpoint()) {
            return self.mint_lineage(from);
        }
        // A stream whose file is gone, as a state_dir lost, takes the sinks' position; a job's
        // file holds its plan, and is not made up.
        let adopt = !found && !self.cfg.once();
        let file_lineage = if found {
            lock(&self.store).lineage.clone().filter(|l| !l.is_empty())
        } else {
            None
        };
        let lineage = file_lineage.clone().unwrap_or_else(new_lineage);
        lock(&self.store).lineage = Some(lineage.clone());
        // The reads give up when the pipeline is stopped.
        let ctx = self.stopping.child();
        let read = self.read_sinks(&ctx, &lineage, adopt);
        ctx.cancel();
        let mut from = from;
        if let Some(agreed) = read? {
            let wrote = lock(&self.store).wrote.clone();
            if found && from.is_some() && wrote.as_deref() == Some(agreed.as_str()) {
                // The file is past the sinks' position by position-only records alone, which
                // no sink was handed.
            } else {
                let cur = from.as_deref().and_then(|f| crate::json::compact(f).ok());
                if cur.as_deref() != Some(agreed.as_str()) {
                    self.log(
                        Level::Info,
                        &format!(
                            "starts from its sinks' checkpoint {agreed}, in preference to its file's"
                        ),
                    );
                    lock(&self.store).wrote = None;
                }
                from = Some(agreed);
            }
        }
        // A lineage new to the file is saved before the sinks write it, so that a crash before
        // the next checkpoint finds it there.
        if file_lineage.as_deref() != Some(lineage.as_str()) {
            self.save_now(from.as_deref())?;
        }
        Ok(from)
    }

    /// Asks each sink for the checkpoint it keeps, telling it `lineage`: the position they all
    /// keep, compacted, when every sink keeps the same one of `lineage` (of any one lineage they
    /// share when `adopt` is true); `None` otherwise.
    fn read_sinks(&self, ctx: &Ctx, lineage: &str, adopt: bool) -> Result<Option<String>, Start> {
        let mut agreed: Option<String> = None;
        let mut shared: Option<String> = None;
        let mut all = true;
        for (i, s) in self.modules.sinks.iter().enumerate() {
            if !s.keeps_checkpoint() {
                all = false;
                continue;
            }
            let name = self.cfg.sinks.get(i).map_or("", |s| s.name.as_str());
            let got = s
                .read_checkpoint(ctx, &self.cfg.name, lineage)
                .map_err(|e| Start::Err(format!("reading sink {name}'s checkpoint: {e}")))?;
            let Some((pos, kept)) = got.filter(|(p, k)| !p.is_empty() && !k.is_empty()) else {
                all = false;
                continue;
            };
            if (!adopt && kept != lineage) || shared.as_ref().is_some_and(|s| *s != kept) {
                all = false;
                continue;
            }
            let compact = crate::json::compact(&pos)
                .map_err(|e| Start::Err(format!("sink {name}'s checkpoint {pos:?}: {e}")))?;
            if agreed.as_ref().is_some_and(|a| *a != compact) {
                all = false;
            }
            agreed = Some(compact);
            shared = Some(kept);
        }
        Ok(agreed.filter(|_| all))
    }

    /// Whether the pipeline's checkpoint is of a job not finished, which a schedule resumes at
    /// once.
    fn interrupted(&self) -> bool {
        match lock(&self.store).load() {
            Err(_) => true,
            Ok(l) => match &l.job {
                Some(p) => p.finished.is_none(),
                None => l.position.is_some(),
            },
        }
    }

    /// Waits for the schedule's next time, and reports false when the pipeline is stopped
    /// first, or the schedule names no time to come.
    fn wait_schedule(&self) -> bool {
        let Some((sched, zone)) = &self.modules.schedule else {
            return false;
        };
        let clock = self.clock();
        let now = time_of(clock.now());
        let Some(next) = sched.next(now.secs, &|t| zone.offset(t)) else {
            self.log(
                Level::Warn,
                &format!(
                    "its schedule {:?} names no time in the next five years",
                    self.cfg.job.as_ref().map_or("", |j| j.schedule.as_str())
                ),
            );
            while !self.stopping.wait(Duration::from_secs(3600)) {}
            return false;
        };
        let at = Time::utc(next, 0);
        lock(&self.job).next = Some(at);
        self.set_state("scheduled", None);
        let mut shown = String::new();
        crate::json::append_time(&mut shown, &at);
        self.log(
            Level::Info,
            &format!("waits for its schedule: it runs next at {shown}"),
        );
        let wait = u64::try_from(next.saturating_sub(now.secs))
            .map(Duration::from_secs)
            .unwrap_or_default()
            .saturating_sub(Duration::from_nanos(u64::from(now.nanos)));
        clock.wait(wait, &self.stopping)
    }

    /// Runs the pipeline, and a job again at each time of its schedule, a job interrupted
    /// resumed at once; until it is stopped, or ends with no schedule (fit's `pipe.loop`).
    fn run(self: &Arc<Pipe>) {
        let scheduled = self.modules.schedule.is_some() && !self.one_run && self.cfg.once();
        let mut again = self.one_run || self.force;
        if scheduled && !self.force && !self.interrupted() {
            if !self.wait_schedule() {
                return;
            }
            again = true;
        }
        loop {
            if matches!(self.run_once(again), Outcome::Stopped | Outcome::Killed) {
                return;
            }
            if !scheduled || !self.wait_schedule() {
                return;
            }
            again = true;
        }
    }

    /// Runs the pipeline from its checkpoint, again after a backoff each time its source fails,
    /// until it ends or is stopped: a job finished is run anew only when `again` is true.
    fn run_once(self: &Arc<Pipe>, again: bool) -> Outcome {
        let mut attempt = 1usize;
        loop {
            let started = self.start(again);
            let err = match started {
                Err(Start::Done(from)) => {
                    self.note_saved(from);
                    self.set_state("finished", None);
                    return Outcome::Finished;
                }
                Err(Start::Crashed) => {
                    self.set_state("killed", None);
                    return Outcome::Killed;
                }
                Err(Start::Err(e)) => e,
                Ok(from) => {
                    self.note_saved(from.clone());
                    self.set_state("running", None);
                    match &from {
                        Some(p) => self.log(Level::Info, &format!("runs from its checkpoint {p}")),
                        None => self.log(Level::Info, "runs from where its source starts"),
                    }
                    let r = RunState::new(self);
                    lock(&self.status).cur = Some(Arc::clone(&r));
                    let out = r.run(from);
                    {
                        let mut s = lock(&self.status);
                        s.cur = None;
                        s.last = r.queue_status();
                    }
                    if r.saved() {
                        attempt = 1;
                    }
                    match out {
                        Outcome::Finished => {
                            self.set_state("finished", None);
                            self.log(Level::Info, "finished");
                            return Outcome::Finished;
                        }
                        Outcome::Stopped => return Outcome::Stopped,
                        Outcome::Killed => {
                            self.set_state("killed", None);
                            self.log(Level::Warn, "was killed");
                            return Outcome::Killed;
                        }
                        Outcome::Failed(e) => {
                            self.set_state("stopped", Some(&e));
                            self.log(Level::Error, &format!("stopped: {e}"));
                            return Outcome::Failed(e);
                        }
                        Outcome::Retry(e) => e,
                    }
                }
            };
            self.note_err(&err);
            let most = self.opts.source_attempts;
            if most > 0 && attempt >= most {
                self.set_state("stopped", Some(&err));
                self.log(
                    Level::Error,
                    &format!("stopped after {attempt} attempts: {err}"),
                );
                return Outcome::Failed(err);
            }
            self.set_state("retrying", Some(&err));
            let wait = self.cfg.backoff(attempt);
            self.log(
                Level::Warn,
                &format!(
                    "{err}; it starts again from its checkpoint in {}",
                    akit_config::duration::format(wait)
                ),
            );
            attempt = attempt.saturating_add(1);
            if !self.stopping.sleep(wait) {
                return Outcome::Stopped;
            }
        }
    }
}

/// Why a run did not start.
enum Start {
    /// The job had finished, and is not to run again; its position.
    Done(Option<String>),
    /// The crash hook killed it while the job's start was saved.
    Crashed,
    /// The checkpoint could not be read or written, or the chunks planned.
    Err(String),
}

struct Running {
    pipe: Arc<Pipe>,
    thread: Option<JoinHandle<()>>,
}

/// Runs pipelines, and moves them to each config applied.
pub struct Runtime {
    opts: Options,
    /// Held for a whole apply or close.
    pipes: Mutex<BTreeMap<String, Running>>,
    events: Arc<Events>,
}

impl Drop for Runtime {
    /// Stops what still runs, as [`close`](Runtime::close) with the stop timeout.
    fn drop(&mut self) {
        self.close(self.opts.stop_timeout);
    }
}

impl std::fmt::Debug for Runtime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Runtime")
            .field("pipelines", &lock(&self.pipes).keys().collect::<Vec<_>>())
            .finish()
    }
}

impl Runtime {
    /// A runtime running no pipeline yet.
    #[must_use]
    pub fn new(mut opts: Options) -> Runtime {
        if opts.stop_timeout.is_zero() {
            opts.stop_timeout = DEFAULT_STOP_TIMEOUT;
        }
        Runtime {
            opts,
            pipes: Mutex::new(BTreeMap::new()),
            events: Arc::new(Events::default()),
        }
    }

    /// Moves the runtime to `s`, `None` for none: starts the pipelines `s` adds, stops those it
    /// removes, and restarts those whose settings or `state_dir` changed, each stopped pipeline
    /// writing what it holds and its checkpoint first. The others run on. It blocks while the
    /// pipelines it stops write what they hold, the stop timeout at most: the control thread's.
    ///
    /// # Errors
    ///
    /// A pipeline's modules that do not load, which leaves every pipeline as it was.
    pub fn apply(&self, s: Option<&SyncConfig>) -> Result<(), String> {
        let mut pipes = lock(&self.pipes);
        let dir = s.map_or("", |s| s.state_dir.as_str());
        let want: BTreeMap<&str, (usize, &Pipeline)> = s
            .map(|s| {
                s.pipelines
                    .iter()
                    .enumerate()
                    .map(|(i, p)| (p.name.as_str(), (i, p)))
                    .collect()
            })
            .unwrap_or_default();
        let same = |r: &Running, p: &Pipeline| r.pipe.cfg == *p && r.pipe.dir == dir;
        let mut start = Vec::new();
        let mut errs = Vec::new();
        for (name, (i, p)) in &want {
            if pipes.get(*name).is_some_and(|r| same(r, p)) {
                continue;
            }
            match load(
                p,
                &self.opts.registry,
                &format!("sync.pipelines[{i}]"),
                true,
            ) {
                Ok(m) => start.push(Pipe::new(dir, p, &self.opts, m, &self.events, false)),
                Err(e) => errs.extend(e.into_iter().map(|(at, msg)| format!("{at}: {msg}"))),
            }
        }
        if !errs.is_empty() {
            return Err(errs.join("; "));
        }
        let stop: Vec<String> = pipes
            .iter()
            .filter(|(name, r)| want.get(name.as_str()).is_none_or(|(_, p)| !same(r, p)))
            .map(|(name, _)| name.clone())
            .collect();
        let stopped: Vec<Running> = stop.iter().filter_map(|n| pipes.remove(n)).collect();
        self.stop_all(stopped, self.opts.stop_timeout);
        for p in start {
            p.log(Level::Info, "starts");
            pipes.insert(p.cfg.name.clone(), Runtime::spawn(p));
        }
        self.events.bump();
        Ok(())
    }

    /// Runs `p` on a thread of its own.
    fn spawn(p: Arc<Pipe>) -> Running {
        let runner = Arc::clone(&p);
        let thread = thread::Builder::new()
            .name(format!("akit-sync-{}", p.cfg.name))
            .spawn(move || runner.run());
        match thread {
            Ok(h) => Running {
                pipe: p,
                thread: Some(h),
            },
            Err(e) => {
                p.set_state("stopped", Some(&format!("starting its thread: {e}")));
                Running {
                    pipe: p,
                    thread: None,
                }
            }
        }
    }

    /// Stops `pipes` at once, waiting for each to write what it holds and its checkpoint,
    /// `grace` at most.
    fn stop_all(&self, pipes: Vec<Running>, grace: Duration) {
        let deadline = Instant::now()
            .checked_add(grace)
            .unwrap_or_else(Instant::now);
        for r in &pipes {
            *lock(&r.pipe.deadline) = Some(deadline);
            r.pipe.stopping.cancel();
        }
        for mut r in pipes {
            if let Some(h) = r.thread.take() {
                let _ = h.join();
            }
            r.pipe.bump();
        }
    }

    /// Stops every pipeline, waiting for each to write what it holds and its checkpoint,
    /// `grace` at most.
    pub fn close(&self, grace: Duration) {
        let mut pipes = lock(&self.pipes);
        let all: Vec<Running> = std::mem::take(&mut *pipes).into_values().collect();
        self.stop_all(all, grace);
        self.events.bump();
    }

    /// Every pipeline's state, by name.
    #[must_use]
    pub fn status(&self) -> Vec<Status> {
        let pipes: Vec<Arc<Pipe>> = lock(&self.pipes)
            .values()
            .map(|r| Arc::clone(&r.pipe))
            .collect();
        pipes.iter().map(|p| p.status()).collect()
    }

    /// The pipeline named `name`, as it runs now.
    pub(crate) fn pipe_named(&self, name: &str) -> Option<Arc<Pipe>> {
        lock(&self.pipes).get(name).map(|r| Arc::clone(&r.pipe))
    }

    /// The state of the pipeline `name`.
    #[must_use]
    pub fn pipeline(&self, name: &str) -> Option<Status> {
        let p = lock(&self.pipes).get(name).map(|r| Arc::clone(&r.pipe))?;
        Some(p.status())
    }

    /// Waits until `cond` holds of the pipelines' states, `timeout` at most, and reports whether
    /// it does; `cond` is asked again at each change of a state, an error, a checkpoint saved or
    /// a source waiting for room.
    pub fn wait(&self, timeout: Duration, mut cond: impl FnMut(&[Status]) -> bool) -> bool {
        let until = Instant::now().checked_add(timeout);
        loop {
            let seen = *lock(&self.events.m);
            if cond(&self.status()) {
                return true;
            }
            let mut g = lock(&self.events.m);
            while *g == seen {
                let left = until.map_or(Duration::from_secs(3600), |u| {
                    u.saturating_duration_since(Instant::now())
                });
                if left.is_zero() {
                    return false;
                }
                g = self
                    .events
                    .cv
                    .wait_timeout(g, left)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
        }
    }

    /// Which start of the pipeline `name` runs: another number once a reload restarted it.
    #[must_use]
    pub fn instance(&self, name: &str) -> Option<u64> {
        lock(&self.pipes).get(name).map(|r| r.pipe.id)
    }
}

/// Runs the pipeline of `s` named `name`, on its own, until it ends, as `akit sync run` does
/// (fit's `RunPipeline`): a job finished before starts anew, its schedule is not waited for, and
/// `opts.source_attempts` bounds its source's failures. When `stop` is done the pipeline is
/// stopped, writing what it holds and its checkpoint first, within `opts.stop_timeout`
/// ([`DEFAULT_STOP_TIMEOUT`] when zero). It blocks, and returns the pipeline's state at its end.
///
/// # Errors
///
/// No such pipeline, or its modules do not load.
pub fn run_pipeline(
    s: &SyncConfig,
    name: &str,
    mut opts: Options,
    stop: &Ctx,
) -> Result<Status, String> {
    let (i, cfg) = s
        .pipelines
        .iter()
        .enumerate()
        .find(|(_, p)| p.name == name)
        .ok_or_else(|| format!("the config has no pipeline {name:?}"))?;
    if opts.stop_timeout.is_zero() {
        opts.stop_timeout = DEFAULT_STOP_TIMEOUT;
    }
    let m = load(cfg, &opts.registry, &format!("sync.pipelines[{i}]"), true).map_err(|e| {
        e.into_iter()
            .map(|(at, msg)| format!("{at}: {msg}"))
            .collect::<Vec<_>>()
            .join("; ")
    })?;
    let grace = opts.stop_timeout;
    let p = Pipe::new(
        &s.state_dir,
        cfg,
        &opts,
        m,
        &Arc::new(Events::default()),
        true,
    );
    let weak = Arc::downgrade(&p);
    stop.on_cancel(move || {
        if let Some(p) = weak.upgrade() {
            *lock(&p.deadline) = Instant::now().checked_add(grace);
            p.stopping.cancel();
        }
    });
    let runner = Arc::clone(&p);
    thread::Builder::new()
        .name(format!("akit-sync-{name}"))
        .spawn(move || runner.run())
        .map_err(|e| format!("starting the pipeline's thread: {e}"))?
        .join()
        .map_err(|_| "the pipeline's thread panicked".to_owned())?;
    Ok(p.status())
}
