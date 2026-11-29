//! The runtime (fit's `sync/runtime.go`): the pipelines a config sets, each run by a thread of
//! its own, again after its source fails, and moved to each config applied: a reload starts the
//! pipelines added, stops those removed and restarts only those whose settings changed, each
//! stopped pipeline writing what it holds and its checkpoint first, within the stop timeout.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use akit_config::sync::{
    Pipeline, SinkModule, Source as SourceRef, Sync as SyncConfig, Transform as TransformRef,
};
use akit_config::{Error, Errors};
use akit_observe::logger::{Level, Logger};

use crate::checkpoint::Store;
use crate::connector::{Ctx, Registry, SINKS, SOURCES, Sink, Source, TRANSFORMS, Transform, lock};
use crate::pipeline::{Outcome, Point, QueueStatus, RunState};
use crate::testconn::{Generate, Memory, Stdout};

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
}

impl std::fmt::Debug for Options {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Options")
            .field("registry", &self.registry)
            .field("stop_timeout", &self.stop_timeout)
            .finish_non_exhaustive()
    }
}

/// A pipeline's modules, loaded.
pub(crate) struct Modules {
    pub(crate) source: Arc<dyn Source>,
    pub(crate) transforms: Mutex<Vec<Box<dyn Transform>>>,
    pub(crate) sinks: Vec<Arc<dyn Sink>>,
    pub(crate) dead_letter: Option<Arc<dyn Sink>>,
}

fn no_module(name: &str, ns: &str) -> String {
    format!("no module {name:?} in {ns}")
}

/// Loads `p`'s modules, `at` its path in the config.
fn load(p: &Pipeline, reg: &Registry, at: &str) -> Result<Modules, Vec<(String, String)>> {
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
        let TransformRef::Module(m) = t else { continue };
        match reg.new_transform(&m.name) {
            None => errs.push((
                format!("{at}.transforms[{i}].module"),
                no_module(&m.name, TRANSFORMS),
            )),
            Some(f) => match f(m.params.as_ref()) {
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
    for (i, s) in p.sinks.iter().enumerate() {
        if let Some(k) = sink(&s.sink, format!("{at}.sinks[{i}].sink")) {
            sinks.push(k);
        }
    }
    let dead_letter = p
        .dead_letter
        .as_ref()
        .and_then(|d| sink(&d.sink, format!("{at}.dead_letter.sink")));
    match source {
        Some(source) if errs.is_empty() => Ok(Modules {
            source,
            transforms: Mutex::new(transforms),
            sinks,
            dead_letter,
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
        if let Err(e) = load(p, reg, &format!("sync.pipelines[{i}]")) {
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

/// A pipeline's state, as the role's status shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// The pipeline's name.
    pub name: String,
    /// `starting`, `running`, `retrying` (its source failed, or its checkpoint cannot be read,
    /// and it starts again after a backoff), `finished` (its source ended, all written),
    /// `stopped` (on_error stop, or a dead letter not written) or `killed` (by a crash hook).
    pub state: &'static str,
    /// The last error, if any.
    pub error: Option<String>,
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
}

#[derive(Default)]
struct PipeStatus {
    state: &'static str,
    error: Option<String>,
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
    pub(crate) modules: Modules,
    pub(crate) store: Mutex<Store>,
    /// Done once the pipeline is to stop.
    pub(crate) stopping: Ctx,
    deadline: Mutex<Option<Instant>>,
    /// The pipeline's own events: a sink done, the stop.
    events: (Mutex<()>, Condvar),
    status: Mutex<PipeStatus>,
    rt_events: Arc<Events>,
}

impl Pipe {
    fn new(
        dir: &str,
        cfg: &Pipeline,
        opts: &Options,
        modules: Modules,
        ev: &Arc<Events>,
    ) -> Arc<Pipe> {
        static IDS: AtomicU64 = AtomicU64::new(1);
        let p = Arc::new(Pipe {
            id: IDS.fetch_add(1, Ordering::Relaxed),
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

    fn log(&self, level: Level, msg: &str) {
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
        }
        self.rt_events.bump();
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
            }
        }
        self.rt_events.bump();
    }

    fn status(&self) -> Status {
        let s = lock(&self.status);
        Status {
            name: self.cfg.name.clone(),
            state: s.state,
            error: s.error.clone(),
            errors: s.errors,
            checkpoint: s.saved.clone(),
            queue: s.cur.as_ref().map_or(s.last, |r| r.queue_status()),
            max_records: self.cfg.records(),
            max_bytes: self.cfg.bytes(),
        }
    }

    /// Runs the pipeline from its checkpoint, again after a backoff each time its source fails,
    /// until it ends or is stopped.
    fn run(self: &Arc<Pipe>) {
        let mut attempt = 1usize;
        loop {
            let loaded = lock(&self.store).load();
            let err = match loaded {
                Err(e) => e,
                Ok(l) => {
                    self.note_saved(l.position.clone());
                    self.set_state("running", None);
                    match &l.position {
                        Some(p) => self.log(Level::Info, &format!("runs from its checkpoint {p}")),
                        None => self.log(Level::Info, "runs from where its source starts"),
                    }
                    let r = RunState::new(self);
                    lock(&self.status).cur = Some(Arc::clone(&r));
                    let out = r.run(l.position);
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
                            return;
                        }
                        Outcome::Stopped => return,
                        Outcome::Killed => {
                            self.set_state("killed", None);
                            self.log(Level::Warn, "was killed");
                            return;
                        }
                        Outcome::Failed(e) => {
                            self.set_state("stopped", Some(&e));
                            self.log(Level::Error, &format!("stopped: {e}"));
                            return;
                        }
                        Outcome::Retry(e) => e,
                    }
                }
            };
            self.note_err(&err);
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
                return;
            }
        }
    }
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
            match load(p, &self.opts.registry, &format!("sync.pipelines[{i}]")) {
                Ok(m) => start.push(Pipe::new(dir, p, &self.opts, m, &self.events)),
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
            let name = p.cfg.name.clone();
            p.log(Level::Info, "starts");
            let runner = Arc::clone(&p);
            let thread = thread::Builder::new()
                .name(format!("akit-sync-{name}"))
                .spawn(move || runner.run());
            match thread {
                Ok(h) => {
                    pipes.insert(
                        name,
                        Running {
                            pipe: p,
                            thread: Some(h),
                        },
                    );
                }
                Err(e) => {
                    p.set_state("stopped", Some(&format!("starting its thread: {e}")));
                    pipes.insert(
                        name,
                        Running {
                            pipe: p,
                            thread: None,
                        },
                    );
                }
            }
        }
        self.events.bump();
        Ok(())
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
