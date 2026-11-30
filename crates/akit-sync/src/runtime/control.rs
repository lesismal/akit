//! What the Admin API and `akit sync` do with the running pipelines (I195, fit's I188 and its
//! `sync/control.go`): their state and counts, pause and resume, a new snapshot, the checkpoint
//! shown, set and reset, a test of the connectors' connections, and a dry run.
//!
//! Every control blocks: a restart waits for the pipeline to write what it holds, a test for the
//! connectors, a dry run for the source. The Admin API calls them on akio's logical pool, never on
//! an I/O thread.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use akit_config::sync::Pipeline;
use akit_observe::logger::Level;

use super::{Modules, Pipe, Running, Runtime, Status, load};
use crate::checkpoint::{Loaded, new_lineage, read as read_checkpoint};
use crate::connector::{Ctx, Registry, Run, Stopped, lock};
use crate::json::{self, Kind};
use crate::record::Record;
use crate::value::Time;

/// Why a control did not do what it was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CtlError {
    /// The runtime runs no pipeline of the name (fit's `ErrNoPipeline`): the Admin API's 404.
    NoPipeline(String),
    /// A change of the checkpoint that would skip or replay records, asked without `confirm`
    /// (fit's `ErrConfirm`), with what the checkpoint is: the Admin API's 409.
    Confirm(String),
    /// What was asked is wrong: a position that is not JSON, a pipeline's config that does not
    /// load. The Admin API's 400.
    Invalid(String),
    /// The checkpoint file could not be read or written: the Admin API's 500.
    Failed(String),
}

impl fmt::Display for CtlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CtlError::NoPipeline(name) => write!(f, "no such pipeline {name:?}"),
            CtlError::Confirm(e) | CtlError::Invalid(e) | CtlError::Failed(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for CtlError {}

fn no_pipeline(name: &str) -> CtlError {
    CtlError::NoPipeline(name.to_owned())
}

/// How many seconds of acknowledgements the meter keeps, and over how many the throughput is
/// reckoned (fit's `rateSeconds` and `rateWindow`).
const RATE_SECONDS: usize = 12;
const RATE_WINDOW: i64 = 10;

/// What a pipeline does, kept across the restarts of its runs and of the controls: the pause
/// and the counts (fit's `pauseGate` and `meter`).
#[derive(Debug, Default)]
pub(crate) struct Shared {
    paused: AtomicBool,
    pub(crate) meter: Meter,
    /// Each sink's counts, in the config's order, and the dead letters' (I196).
    pub(super) sinks: Vec<super::metrics::SinkMeter>,
    pub(super) dead_letters: super::metrics::DeadLetterMeter,
}

impl Shared {
    /// The shared state of a pipeline of `sinks` sinks.
    pub(crate) fn new(sinks: usize) -> Shared {
        Shared {
            sinks: (0..sinks)
                .map(|_| super::metrics::SinkMeter::default())
                .collect(),
            ..Shared::default()
        }
    }

    /// Whether [`Runtime::pause`] holds the source.
    pub(crate) fn paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    /// Adds to `st` what the pause and the meter say (fit's `pipe.fill`).
    pub(super) fn fill(&self, st: &mut Status) {
        st.paused = self.paused();
        if st.paused && st.state == "running" {
            st.state = "paused";
        }
        let m = &self.meter;
        st.read = m.read.load(Ordering::Relaxed);
        st.read_bytes = m.read_bytes.load(Ordering::Relaxed);
        st.acknowledged = m.done.load(Ordering::Relaxed);
        st.failed = m.failed.load(Ordering::Relaxed);
        let now = Time::now();
        let r = lock(&m.rate);
        st.throughput = r.rate(now.secs);
        if let (Some(c), Some(a)) = (r.commit, r.acked) {
            st.last_commit = Some(c);
            st.lag_seconds = seconds_between(&c, &a).max(0.0);
        }
    }
}

/// `b - a` in seconds.
#[allow(clippy::cast_precision_loss)]
fn seconds_between(a: &Time, b: &Time) -> f64 {
    let secs = b.secs.saturating_sub(a.secs) as f64;
    secs + (f64::from(b.nanos) - f64::from(a.nanos)) / 1e9
}

/// A pipeline's counts since the runtime started it (fit's `meter`).
#[derive(Debug, Default)]
pub(crate) struct Meter {
    read: AtomicU64,
    read_bytes: AtomicU64,
    done: AtomicU64,
    failed: AtomicU64,
    rate: Mutex<Rate>,
}

#[derive(Debug, Default)]
struct Rate {
    /// The records acknowledged in each of the last seconds, by the second (Unix time) they fell
    /// in.
    secs: [i64; RATE_SECONDS],
    counts: [u64; RATE_SECONDS],
    /// The commit time of the last record acknowledged that has one, and when it was.
    commit: Option<Time>,
    acked: Option<Time>,
}

impl Rate {
    /// The records acknowledged a second over the last [`RATE_WINDOW`] whole seconds.
    #[allow(clippy::cast_precision_loss)]
    fn rate(&self, now: i64) -> f64 {
        let n: u64 = self
            .secs
            .iter()
            .zip(self.counts.iter())
            .filter(|(s, _)| **s < now && **s >= now.saturating_sub(RATE_WINDOW))
            .map(|(_, c)| *c)
            .sum();
        n as f64 / RATE_WINDOW as f64
    }
}

impl Meter {
    /// Counts a record read, of `bytes` as the queue reckons them.
    pub(crate) fn read(&self, bytes: u64) {
        self.read.fetch_add(1, Ordering::Relaxed);
        self.read_bytes.fetch_add(bytes, Ordering::Relaxed);
    }

    /// Counts `n` records the mark passed, `failed` of them taken by on_error, the last with a
    /// commit time at `commit` (fit's `meter.passed`).
    pub(crate) fn passed(&self, n: u64, failed: u64, commit: Option<Time>) {
        self.done.fetch_add(n, Ordering::Relaxed);
        self.failed.fetch_add(failed, Ordering::Relaxed);
        let now = Time::now();
        let mut r = lock(&self.rate);
        let i = usize::try_from(now.secs.rem_euclid(RATE_SECONDS as i64)).unwrap_or(0);
        if let (Some(s), Some(c)) = (r.secs.get(i).copied(), r.counts.get_mut(i)) {
            if s != now.secs {
                *c = 0;
            }
            *c = c.saturating_add(n);
        }
        if let Some(s) = r.secs.get_mut(i) {
            *s = now.secs;
        }
        if commit.is_some() {
            r.commit = commit;
            r.acked = Some(now);
        }
    }
}

impl Status {
    /// Appends the state's compact JSON, as Go's `encoding/json` writes fit's `Status`: the
    /// checkpoint, the JSON it is, last.
    pub fn append_json(&self, b: &mut String) {
        b.push_str("{\"name\":");
        json::append_string(b, &self.name);
        b.push_str(",\"state\":");
        json::append_string(b, self.state);
        if self.paused {
            b.push_str(",\"paused\":true");
        }
        if let Some(e) = self.error.as_deref().filter(|e| !e.is_empty()) {
            b.push_str(",\"error\":");
            json::append_string(b, e);
        }
        if let Some(t) = &self.error_at {
            b.push_str(",\"error_at\":");
            append_time(b, t);
        }
        b.push_str(",\"errors\":");
        b.push_str(&self.errors.to_string());
        if let Some(j) = &self.job {
            b.push_str(",\"job\":");
            j.append_json(b);
        }
        if let Some(t) = &self.next {
            b.push_str(",\"next\":");
            append_time(b, t);
        }
        b.push_str(&format!(
            ",\"queue\":{{\"records\":{},\"bytes\":{},\"max_records\":{},\"max_bytes\":{}}}",
            self.queue.records, self.queue.bytes, self.max_records, self.max_bytes
        ));
        b.push_str(&format!(
            ",\"read\":{},\"acknowledged\":{},\"failed\":{},\"throughput\":",
            self.read, self.acknowledged, self.failed
        ));
        append_go_float(b, self.throughput);
        if let Some(t) = &self.last_commit {
            b.push_str(",\"last_commit\":");
            append_time(b, t);
        }
        if self.lag_seconds != 0.0 {
            b.push_str(",\"lag_seconds\":");
            append_go_float(b, self.lag_seconds);
        }
        b.push_str(",\"read_bytes\":");
        b.push_str(&self.read_bytes.to_string());
        if let Some(l) = &self.source_lag {
            b.push_str(",\"source_lag\":{\"behind\":");
            b.push_str(&l.behind.to_string());
            b.push_str(",\"unit\":");
            json::append_string(b, &l.unit);
            b.push_str(",\"at\":");
            append_time(b, &l.at);
            b.push('}');
        }
        super::metrics::append_json(self, b);
        if let Some(c) = self.checkpoint.as_deref().filter(|c| !c.is_empty()) {
            b.push_str(",\"checkpoint\":");
            b.push_str(&json::compact(c).unwrap_or_else(|_| "null".into()));
        }
        b.push('}');
    }
}

/// `t` as a JSON string, as Go writes a `time.Time`.
fn append_time(b: &mut String, t: &Time) {
    b.push('"');
    json::append_time(b, t);
    b.push('"');
}

/// `f` as Go's `encoding/json` writes a float64: `'f'` between 1e-6 and 1e21, `'e'` otherwise.
pub(crate) fn append_go_float(b: &mut String, f: f64) {
    if !f.is_finite() {
        b.push('0');
        return;
    }
    let a = f.abs();
    if a != 0.0 && !(1e-6..1e21).contains(&a) {
        json::append_float(b, f);
    } else {
        b.push_str(&format!("{f}"));
    }
}

/// The checkpoint file as it is: its JSON and what akit reads of it; `None` when there is none.
/// The crash's temporary files are left alone: the running pipeline may be writing one.
fn peek(p: &Pipe) -> Result<Option<(String, Loaded)>, CtlError> {
    let path = lock(&p.store).path();
    let data = match fs::read(&path) {
        Ok(d) => d,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(CtlError::Failed(format!(
                "the checkpoint {}: {e}",
                path.display()
            )));
        }
    };
    let text = String::from_utf8_lossy(&data).into_owned();
    let l = read_checkpoint(&text)
        .map_err(|e| CtlError::Failed(format!("the checkpoint {}: {e}", path.display())))?;
    let doc = json::compact(&text)
        .map_err(|e| CtlError::Failed(format!("the checkpoint {}: {e}", path.display())))?;
    Ok(Some((doc, l)))
}

/// The `saved` member of a checkpoint file's JSON.
fn saved_of(doc: &str) -> String {
    let Ok(n) = json::parse(doc) else {
        return String::new();
    };
    let Kind::Obj(members) = &n.kind else {
        return String::new();
    };
    members
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("saved"))
        .and_then(|(_, v)| match &v.kind {
            Kind::Str(s) => Some(s.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

/// [`CtlError::Confirm`], with what the checkpoint is, unless `confirm` or `same` says the change
/// leaves the checkpoint as it is (fit's `checkConfirm`).
fn check_confirm(
    p: &Pipe,
    confirm: bool,
    same: &dyn Fn(Option<&Loaded>) -> bool,
) -> Result<(), CtlError> {
    if confirm {
        return Ok(());
    }
    let c = peek(p)?;
    if same(c.as_ref().map(|(_, l)| l)) {
        return Ok(());
    }
    let (pos, saved) = c.map_or_else(Default::default, |(doc, l)| {
        (l.position.unwrap_or_default(), saved_of(&doc))
    });
    Err(CtlError::Confirm(format!(
        "it would skip or replay records: confirm it: the checkpoint of pipeline {} is {pos}, saved {saved}",
        p.cfg.name
    )))
}

/// Removes the checkpoint file, if any, durably.
fn remove_checkpoint(p: &Pipe) -> Result<(), CtlError> {
    let (path, dir) = {
        let st = lock(&p.store);
        (st.path(), st.dir.clone())
    };
    match fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(CtlError::Failed(format!(
                "removing the checkpoint {}: {e}",
                path.display()
            )));
        }
    }
    if let Ok(d) = fs::File::open(&dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

impl Runtime {
    /// The pipeline `name`, its lock held for no longer than the lookup.
    fn pipe_of(&self, name: &str) -> Result<Arc<Pipe>, CtlError> {
        lock(&self.pipes)
            .get(name)
            .map(|r| Arc::clone(&r.pipe))
            .ok_or_else(|| no_pipeline(name))
    }

    /// Stops the pipeline `name`, writing what it holds and its checkpoint, calls `between`
    /// with the pipe it runs again as, and runs that: with `force`, a job runs at once, anew if
    /// it had finished, whatever its schedule (fit's `restart`). `pipes` is the runtime's, held.
    /// The pipeline runs again even when `between` fails, whose error is returned.
    pub(super) fn restart(
        &self,
        pipes: &mut BTreeMap<String, Running>,
        name: &str,
        force: bool,
        between: impl FnOnce(&Pipe) -> Result<(), CtlError>,
    ) -> Result<Arc<Pipe>, CtlError> {
        let Some(r) = pipes.remove(name) else {
            return Err(no_pipeline(name));
        };
        let old = Arc::clone(&r.pipe);
        self.stop_all(vec![r], self.opts.stop_timeout);
        let p = Pipe::again(&old, force);
        let res = between(&p);
        pipes.insert(name.to_owned(), Runtime::spawn(Arc::clone(&p)));
        self.events.bump();
        res.map(|()| p)
    }

    /// Holds the source of the pipeline `name` at its next record: what it read is still
    /// written, and the checkpoint still saved as the sinks acknowledge it, so that a paused
    /// pipeline's checkpoint comes to cover all it read. It stays paused until
    /// [`resume`](Runtime::resume), across its runs' restarts and the controls', but not across a
    /// reload that changes it or akit starting again (fit's `Pause`).
    ///
    /// # Errors
    ///
    /// [`CtlError::NoPipeline`].
    pub fn pause(&self, name: &str) -> Result<Status, CtlError> {
        let p = self.pipe_of(name)?;
        if !p.ctl.paused.swap(true, Ordering::AcqRel) {
            p.log(Level::Info, "is paused");
            p.bump();
        }
        Ok(p.status())
    }

    /// Lets the source of the pipeline `name` go on; a pipeline that stopped (on_error stop, a
    /// dead letter not written) or was killed starts again from its checkpoint, so that a fixed
    /// sink needs no reload (fit's `Resume`).
    ///
    /// # Errors
    ///
    /// [`CtlError::NoPipeline`].
    pub fn resume(&self, name: &str) -> Result<Status, CtlError> {
        let mut pipes = lock(&self.pipes);
        let p = pipes
            .get(name)
            .map(|r| Arc::clone(&r.pipe))
            .ok_or_else(|| no_pipeline(name))?;
        if p.ctl.paused.swap(false, Ordering::AcqRel) {
            p.log(Level::Info, "resumes");
            let cur = lock(&p.status).cur.clone();
            if let Some(r) = cur {
                r.wake_paused();
            }
            p.bump();
        }
        let state = lock(&p.status).state;
        if matches!(state, "stopped" | "killed") {
            p.log(Level::Info, "starts again from its checkpoint");
            let p = self.restart(&mut pipes, name, false, |_| Ok(()))?;
            drop(pipes);
            return Ok(p.status());
        }
        drop(pipes);
        Ok(p.status())
    }

    /// Runs the pipeline `name` again from its source's start: its checkpoint is removed and it
    /// restarts at once, so that a source starts as its params say (a database's snapshot then
    /// its changes), and a job starts anew, whatever its schedule (fit's `Snapshot`). It replays
    /// what the sinks have, so it takes `confirm` when there is a checkpoint.
    ///
    /// # Errors
    ///
    /// [`CtlError::NoPipeline`], [`CtlError::Confirm`], or the checkpoint not removed.
    pub fn snapshot(&self, name: &str, confirm: bool) -> Result<Status, CtlError> {
        self.drop_checkpoint(name, confirm, true)
    }

    /// Removes the checkpoint of the pipeline `name` and restarts it, so that its source starts
    /// where its params say: which skips or replays records, so it takes `confirm` when there is
    /// a checkpoint. A job with a schedule waits for its next time (fit's `ResetCheckpoint`).
    ///
    /// # Errors
    ///
    /// As [`snapshot`](Runtime::snapshot)'s.
    pub fn reset_checkpoint(&self, name: &str, confirm: bool) -> Result<Status, CtlError> {
        self.drop_checkpoint(name, confirm, false)
    }

    fn drop_checkpoint(&self, name: &str, confirm: bool, force: bool) -> Result<Status, CtlError> {
        let mut pipes = lock(&self.pipes);
        let p = pipes
            .get(name)
            .map(|r| Arc::clone(&r.pipe))
            .ok_or_else(|| no_pipeline(name))?;
        let none = |c: Option<&Loaded>| c.is_none_or(|c| c.position.is_none() && c.job.is_none());
        check_confirm(&p, confirm, &none)?;
        let what = if force { "snapshot" } else { "reset" };
        let p = self.restart(&mut pipes, name, force, |p| {
            // What the stop saved is past what was confirmed, which was dropping it all.
            remove_checkpoint(p)?;
            {
                // The next start makes a lineage; but sinks that keep the checkpoint keep it of
                // the lineage dropped: a file of a new lineage and no position says it was
                // dropped, not lost (fit's `dropCheckpoint`, decision 298).
                let mut st = lock(&p.store);
                st.lineage = None;
                st.wrote = None;
                if p.modules.sinks.iter().any(|s| s.keeps_checkpoint()) {
                    st.lineage = Some(new_lineage());
                    st.save(None, None, &|| false)
                        .map_err(|e| CtlError::Failed(format!("saving the checkpoint: {e}")))?;
                }
            }
            p.note_saved(None);
            lock(&p.job).progress = None;
            p.log(
                Level::Warn,
                &format!(
                    "its checkpoint is removed ({what}): it starts again from where its source starts"
                ),
            );
            Ok(())
        })?;
        drop(pipes);
        Ok(p.status())
    }

    /// The checkpoint of the pipeline `name`, the file's compact JSON as fit's `Checkpoint`
    /// marshals it; `None` when none was saved yet.
    ///
    /// # Errors
    ///
    /// [`CtlError::NoPipeline`], or the file that cannot be read.
    pub fn checkpoint(&self, name: &str) -> Result<Option<String>, CtlError> {
        let p = self.pipe_of(name)?;
        Ok(peek(&p)?.map(|(doc, _)| doc))
    }

    /// Sets the checkpoint of the pipeline `name` to `pos`, JSON in the source's own form as
    /// [`checkpoint`](Runtime::checkpoint) shows it, and restarts the pipeline from it: the
    /// pipeline is stopped first, writing what it holds, so that its checkpoint is not saved over
    /// `pos`. A job's progress is kept, its `finished` cleared, so the job goes on from `pos` at
    /// once. A position other than the one saved skips or replays records, so it takes `confirm`
    /// (fit's `SetCheckpoint`). It answers the checkpoint as it is then.
    ///
    /// # Errors
    ///
    /// [`CtlError::Invalid`] for a position empty or not JSON, [`CtlError::NoPipeline`],
    /// [`CtlError::Confirm`], or the file not written.
    pub fn set_checkpoint(
        &self,
        name: &str,
        pos: &str,
        confirm: bool,
    ) -> Result<Option<String>, CtlError> {
        let pos = pos.trim();
        if pos.is_empty() || pos == "null" {
            return Err(CtlError::Invalid(
                "the position is empty: reset the checkpoint to remove it".into(),
            ));
        }
        let compact = json::compact(pos)
            .map_err(|e| CtlError::Invalid(format!("the position is not JSON: {e}")))?;
        let same = |c: Option<&Loaded>| {
            c.and_then(|c| c.position.as_deref())
                .and_then(|p| json::compact(p).ok())
                .is_some_and(|cur| cur == compact)
        };
        let mut pipes = lock(&self.pipes);
        let p = pipes
            .get(name)
            .map(|r| Arc::clone(&r.pipe))
            .ok_or_else(|| no_pipeline(name))?;
        check_confirm(&p, confirm, &same)?;
        let p = self.restart(&mut pipes, name, false, |p| {
            // The checkpoint may have moved while the pipeline stopped.
            check_confirm(p, confirm, &same)?;
            let mut prog = peek(p)?.and_then(|(_, l)| l.job);
            if let Some(g) = prog.as_mut() {
                g.finished = None;
            }
            {
                let mut st = lock(&p.store);
                // A position set by hand starts a lineage (fit's `SetCheckpoint`, decision 298).
                st.lineage = Some(new_lineage());
                st.wrote = None;
                st.save(Some(&compact), prog.as_ref(), &|| false)
                    .map_err(|e| CtlError::Failed(format!("saving the checkpoint: {e}")))?;
            }
            p.note_saved(Some(compact.clone()));
            p.log(Level::Warn, &format!("its checkpoint is set to {compact}"));
            Ok(())
        })?;
        drop(pipes);
        Ok(peek(&p)?.map(|(doc, _)| doc))
    }

    /// Tests the connections of the pipeline `name`, through the modules it runs: its source,
    /// sinks and dead_letter sink, [`TEST_TIMEOUT`] at most, `ctx` ending them sooner (fit's
    /// `Test`). The runtime is held meanwhile, so that a reload does not let the modules go.
    ///
    /// # Errors
    ///
    /// [`CtlError::NoPipeline`].
    pub fn test(&self, name: &str, ctx: &Ctx) -> Result<Vec<TestResult>, CtlError> {
        let pipes = lock(&self.pipes);
        let p = pipes.get(name).ok_or_else(|| no_pipeline(name))?;
        Ok(test_modules(&p.pipe.cfg, &p.pipe.modules, ctx))
    }

    /// Reads the first records of the pipeline `name`, from its checkpoint, through its
    /// transforms, and returns them, writing nothing and saving no position: its source and
    /// transforms are loaded anew for it, so that the pipeline runs on meanwhile, and no sink is
    /// loaded. A job's snapshot split in chunks is read from its start, since its checkpoint is
    /// the job's (fit's `DryRun`).
    ///
    /// # Errors
    ///
    /// [`CtlError::NoPipeline`], the checkpoint not read, or the modules not loaded.
    pub fn dry_run(&self, name: &str, opts: &DryRunOptions) -> Result<DryRun, CtlError> {
        let p = self.pipe_of(name)?;
        let mut from = None;
        if !opts.from_start {
            if let Some((_, l)) = peek(&p)? {
                if l.job.as_ref().is_none_or(|j| j.chunks.is_empty()) {
                    from = l.position;
                }
            }
        }
        dry_run_pipeline(&p.cfg, from, &self.opts.registry, opts)
    }

    /// The registry the runtime loads its pipelines' modules with.
    #[must_use]
    pub fn registry(&self) -> &Registry {
        &self.opts.registry
    }
}

/// A connection test bounds itself to this (fit's `TestTimeout`).
pub const TEST_TIMEOUT: Duration = Duration::from_secs(10);

/// The test of one of a pipeline's connectors (fit's `TestResult`).
#[derive(Debug, Clone, PartialEq)]
pub struct TestResult {
    /// `source`, `sink <name>` or `dead_letter <name>`.
    pub part: String,
    /// The connector's module.
    pub module: String,
    /// False for a connector that has no test.
    pub tested: bool,
    /// The test passed.
    pub ok: bool,
    /// Why it did not, or why the connector has no test.
    pub error: Option<String>,
    /// What a test found that passes but loses data (fit's `WarningTester`).
    pub warnings: Vec<String>,
    /// How long it took, in milliseconds.
    pub took_ms: f64,
}

impl TestResult {
    /// Appends the result's compact JSON, as fit's.
    pub fn append_json(&self, b: &mut String) {
        b.push_str("{\"part\":");
        json::append_string(b, &self.part);
        b.push_str(",\"module\":");
        json::append_string(b, &self.module);
        b.push_str(if self.tested {
            ",\"tested\":true"
        } else {
            ",\"tested\":false"
        });
        b.push_str(if self.ok {
            ",\"ok\":true"
        } else {
            ",\"ok\":false"
        });
        if let Some(e) = self.error.as_deref().filter(|e| !e.is_empty()) {
            b.push_str(",\"error\":");
            json::append_string(b, e);
        }
        if !self.warnings.is_empty() {
            b.push_str(",\"warnings\":[");
            for (i, w) in self.warnings.iter().enumerate() {
                if i > 0 {
                    b.push(',');
                }
                json::append_string(b, w);
            }
            b.push(']');
        }
        b.push_str(",\"took_ms\":");
        append_go_float(b, self.took_ms);
        b.push('}');
    }
}

/// Whether every connector tested passed (fit's `Passed`).
#[must_use]
pub fn passed(res: &[TestResult]) -> bool {
    res.iter().all(|t| !t.tested || t.ok)
}

/// Tests the connections of `cfg`, a pipeline that need not run: its modules are loaded with
/// `reg`, tested and let go (fit's `TestPipeline`).
///
/// # Errors
///
/// [`CtlError::Invalid`]: the modules that do not load.
pub fn test_pipeline(
    cfg: &Pipeline,
    reg: &Registry,
    ctx: &Ctx,
) -> Result<Vec<TestResult>, CtlError> {
    let m = load(cfg, reg, "sync.pipelines[0]", true).map_err(load_error)?;
    Ok(test_modules(cfg, &m, ctx))
}

fn load_error(errs: Vec<(String, String)>) -> CtlError {
    CtlError::Invalid(
        errs.into_iter()
            .map(|(at, msg)| format!("{at}: {msg}"))
            .collect::<Vec<_>>()
            .join("; "),
    )
}

/// What a module's [`Source::connection_test`](crate::Source::connection_test) or
/// [`Sink::connection_test`](crate::Sink::connection_test) is.
type TestFn<'a> = Box<dyn FnOnce(&Ctx) -> Option<Result<Vec<String>, String>> + Send + 'a>;

/// Tests `m`'s connectors at once, each on a thread of its own, [`TEST_TIMEOUT`] at most (fit's
/// `testModules`).
fn test_modules(cfg: &Pipeline, m: &Modules, ctx: &Ctx) -> Vec<TestResult> {
    let mut parts: Vec<(String, String, TestFn<'_>)> = vec![(
        "source".to_owned(),
        cfg.source.name().to_owned(),
        Box::new(|c: &Ctx| m.source.connection_test(c)),
    )];
    for (s, k) in cfg.sinks.iter().zip(m.sinks.iter()) {
        parts.push((
            format!("sink {}", s.name),
            s.sink.name().to_owned(),
            Box::new(|c: &Ctx| k.connection_test(c)),
        ));
    }
    if let (Some(d), Some(k)) = (&cfg.dead_letter, &m.dead_letter) {
        parts.push((
            format!("dead_letter {}", d.name),
            d.sink.name().to_owned(),
            Box::new(|c: &Ctx| k.connection_test(c)),
        ));
    }
    let tctx = ctx.child();
    thread::scope(|sc| {
        let watch = tctx.clone();
        sc.spawn(move || {
            if !watch.wait(TEST_TIMEOUT) {
                watch.cancel();
            }
        });
        let handles: Vec<_> = parts
            .into_iter()
            .map(|(part, module, f)| {
                let c = tctx.clone();
                sc.spawn(move || {
                    let start = Instant::now();
                    let res = f(&c);
                    let took_ms = start.elapsed().as_secs_f64() * 1000.0;
                    let mut t = TestResult {
                        part,
                        module,
                        tested: res.is_some(),
                        ok: false,
                        error: None,
                        warnings: Vec::new(),
                        took_ms,
                    };
                    match res {
                        None => {
                            t.took_ms = 0.0;
                            t.error = Some(
                                "the module has no connection test: a dry run reads from a source"
                                    .into(),
                            );
                        }
                        Some(Ok(w)) => {
                            t.ok = true;
                            t.warnings = w;
                        }
                        Some(Err(e)) => t.error = Some(e),
                    }
                    t
                })
            })
            .collect();
        let out: Vec<TestResult> = handles
            .into_iter()
            .map(|h| {
                h.join().unwrap_or_else(|_| TestResult {
                    part: String::new(),
                    module: String::new(),
                    tested: true,
                    ok: false,
                    error: Some("the test panicked".into()),
                    warnings: Vec::new(),
                    took_ms: 0.0,
                })
            })
            .collect();
        // The watcher ends with the tests.
        tctx.cancel();
        out
    })
}

/// A dry run reads this many source records when its options say none (fit's).
pub const DEFAULT_DRY_RUN_RECORDS: usize = 10;
/// The most source records a dry run reads.
pub const MAX_DRY_RUN_RECORDS: usize = 1000;
/// How long a dry run waits for its records when its options say nothing.
pub const DEFAULT_DRY_RUN_TIMEOUT: Duration = Duration::from_secs(5);
/// The longest a dry run waits.
pub const MAX_DRY_RUN_TIMEOUT: Duration = Duration::from_secs(60);
/// The most bytes of records, by their size, a dry run reads.
pub const MAX_DRY_RUN_BYTES: usize = 4 << 20;

/// How long a source is waited for once a dry run has what it wants, before it is answered
/// without it (fit's `dryRunGrace`).
const DRY_RUN_GRACE: Duration = Duration::from_secs(5);

/// A dry run's bounds (fit's `DryRunOptions`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DryRunOptions {
    /// How many source records to read: [`DEFAULT_DRY_RUN_RECORDS`] when 0, at most
    /// [`MAX_DRY_RUN_RECORDS`].
    pub limit: usize,
    /// How long to wait for them: [`DEFAULT_DRY_RUN_TIMEOUT`] when zero, at most
    /// [`MAX_DRY_RUN_TIMEOUT`]. A stream with fewer new records answers with those it read.
    pub timeout: Duration,
    /// Read from where the source starts, as without a checkpoint.
    pub from_start: bool,
}

/// What a dry run read, and what the transforms made of it (fit's `DryRun`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DryRun {
    /// The position the source read from, `None` for its start.
    pub from: Option<String>,
    /// The source's records, each with what the transforms made of it.
    pub records: Vec<DryRunRecord>,
    /// The source reached its end.
    pub ended: bool,
    /// The timeout came before the limit.
    pub timed_out: bool,
    /// The source's error, if it failed.
    pub source_error: Option<String>,
}

/// A source record of a dry run, in its canonical JSON, and what the transforms made of it:
/// the records the sinks would be handed, or the error of the transform that failed it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DryRunRecord {
    /// The source's record, in its canonical JSON.
    pub input: String,
    /// What the transforms made of it, each in its canonical JSON.
    pub out: Vec<String>,
    /// The error of the transform that failed it.
    pub error: Option<String>,
}

impl DryRun {
    /// Appends the dry run's compact JSON, as fit's.
    pub fn append_json(&self, b: &mut String) {
        b.push('{');
        if let Some(f) = self.from.as_deref().filter(|f| !f.is_empty()) {
            b.push_str("\"from\":");
            b.push_str(&json::compact(f).unwrap_or_else(|_| "null".into()));
            b.push(',');
        }
        b.push_str("\"records\":[");
        for (i, r) in self.records.iter().enumerate() {
            if i > 0 {
                b.push(',');
            }
            b.push_str("{\"in\":");
            b.push_str(&r.input);
            b.push_str(",\"out\":[");
            b.push_str(&r.out.join(","));
            b.push(']');
            if let Some(e) = &r.error {
                b.push_str(",\"error\":");
                json::append_string(b, e);
            }
            b.push('}');
        }
        b.push(']');
        if self.ended {
            b.push_str(",\"ended\":true");
        }
        if self.timed_out {
            b.push_str(",\"timed_out\":true");
        }
        if let Some(e) = self.source_error.as_deref().filter(|e| !e.is_empty()) {
            b.push_str(",\"source_error\":");
            json::append_string(b, e);
        }
        b.push('}');
    }
}

/// What a dry run's source thread tells.
enum Msg {
    /// The run's context was cancelled: the dry run has its records, or the time is up.
    Cancelled,
    /// The source returned.
    Done(Result<(), String>),
}

/// The records a dry run read, and their bytes.
#[derive(Default)]
struct Taken {
    recs: Vec<Record>,
    size: usize,
    /// No more are taken.
    closed: bool,
}

/// Reads the first records of `cfg`'s source from `from` (`None` for its start) through its
/// transforms, as [`Runtime::dry_run`] does, for a pipeline that need not run: its source and
/// transforms are loaded with `reg` (fit's `DryRunPipeline`).
///
/// # Errors
///
/// [`CtlError::Invalid`]: the modules that do not load.
pub fn dry_run_pipeline(
    cfg: &Pipeline,
    from: Option<String>,
    reg: &Registry,
    opts: &DryRunOptions,
) -> Result<DryRun, CtlError> {
    let limit = match opts.limit {
        0 => DEFAULT_DRY_RUN_RECORDS,
        n => n.min(MAX_DRY_RUN_RECORDS),
    };
    let timeout = match opts.timeout {
        d if d.is_zero() => DEFAULT_DRY_RUN_TIMEOUT,
        d => d.min(MAX_DRY_RUN_TIMEOUT),
    };
    let m = load(cfg, reg, "sync.pipelines[0]", false).map_err(load_error)?;
    let ctx = Ctx::new();
    let taken = Arc::new(Mutex::new(Taken::default()));
    let (tx, rx) = mpsc::channel::<Msg>();
    {
        let tx = tx.clone();
        ctx.on_cancel(move || {
            let _ = tx.send(Msg::Cancelled);
        });
    }
    // The source runs as a pipeline named apart from the running one, so that one found by its
    // pipeline's name (the http source) does not take its place.
    let name = format!("{}#dry-run", cfg.name);
    let source = Arc::clone(&m.source);
    {
        let (ctx, taken, from) = (ctx.clone(), Arc::clone(&taken), from.clone());
        let spawned = thread::Builder::new()
            .name("akit-sync-dry-run".into())
            .spawn(move || {
                let emit = |r: Record| -> Result<(), Stopped> {
                    let mut t = lock(&taken);
                    if t.closed
                        || t.recs.len() >= limit
                        || t.size >= MAX_DRY_RUN_BYTES
                        || ctx.is_done()
                    {
                        return Err(Stopped);
                    }
                    t.size = t.size.saturating_add(r.size());
                    t.recs.push(r);
                    let full = t.recs.len() >= limit || t.size >= MAX_DRY_RUN_BYTES;
                    drop(t);
                    if full {
                        ctx.cancel();
                    }
                    Ok(())
                };
                let run = Run::new(from, true, &name, &emit);
                let res = source.run(&ctx, &run);
                let _ = tx.send(Msg::Done(res));
            });
        if let Err(e) = spawned {
            return Err(CtlError::Failed(format!(
                "starting the source's thread: {e}"
            )));
        }
    }
    let started = Instant::now();
    let mut ended: Option<Result<(), String>> = None;
    let mut timed_out_wait = false;
    // Until the source returns, has what is wanted, or the time is up.
    let left = started
        .checked_add(timeout)
        .map_or(timeout, |d| d.saturating_duration_since(Instant::now()));
    match rx.recv_timeout(left) {
        Ok(Msg::Done(r)) => ended = Some(r),
        Err(mpsc::RecvTimeoutError::Timeout) => timed_out_wait = true,
        Ok(Msg::Cancelled) | Err(mpsc::RecvTimeoutError::Disconnected) => {}
    }
    if ended.is_none() {
        ctx.cancel();
        let until = Instant::now().checked_add(DRY_RUN_GRACE);
        loop {
            let left = until.map_or(DRY_RUN_GRACE, |u| {
                u.saturating_duration_since(Instant::now())
            });
            match rx.recv_timeout(left) {
                Ok(Msg::Done(r)) => {
                    ended = Some(r);
                    break;
                }
                Ok(Msg::Cancelled) => {}
                // A source that does not return when asked is let go once it does, and
                // answered without.
                Err(_) => break,
            }
        }
    }
    ctx.cancel();
    let (got, full) = {
        let mut t = lock(&taken);
        t.closed = true;
        let full = t.recs.len() >= limit || t.size >= MAX_DRY_RUN_BYTES;
        (std::mem::take(&mut t.recs), full)
    };
    let timed_out = !full && timed_out_wait;
    let mut out = DryRun {
        from,
        timed_out,
        ..DryRun::default()
    };
    // The source's own end or error counts only when it came before the dry run had what it
    // wanted or timed out, which ends the source too.
    if !full && !timed_out {
        match ended {
            Some(Ok(())) => out.ended = true,
            Some(Err(e)) if e != Stopped.to_string() => out.source_error = Some(e),
            _ => {}
        }
    }
    let names: Vec<&str> = cfg
        .transforms
        .iter()
        .map(akit_config::sync::Transform::name)
        .collect();
    let ins: Vec<Arc<Record>> = got.into_iter().map(Arc::new).collect();
    let staged = {
        let mut ts = lock(&m.transforms);
        crate::stages::run(&mut ts, ins.clone())
    };
    let mut made = staged.outs.into_iter().peekable();
    for (i, r) in ins.iter().enumerate() {
        let mut d = DryRunRecord {
            input: r
                .to_json()
                .unwrap_or_else(|e| json_string(&format!("the record: {e}"))),
            ..DryRunRecord::default()
        };
        let mut outs = Vec::new();
        while let Some((_, o)) = made.next_if(|(src, _)| *src == i) {
            outs.push(o);
        }
        if let Some((t, e)) = staged.errs.get(i).cloned().flatten() {
            let module = names.get(t).copied().unwrap_or_default();
            d.error = Some(format!("transform {t} ({module}): {e}"));
        } else {
            d.out = outs
                .iter()
                .map(|o| {
                    o.to_json()
                        .unwrap_or_else(|e| json_string(&format!("the record: {e}")))
                })
                .collect();
        }
        out.records.push(d);
    }
    Ok(out)
}

fn json_string(s: &str) -> String {
    let mut b = String::new();
    json::append_string(&mut b, s);
    b
}

/// Reads `data`, a pipeline's config as `sync.pipelines[]` holds one, and checks it as a config's
/// is checked: its names and references; its modules when they are loaded (fit's
/// `ParsePipeline`). Errors name the field by its path in a config holding only it,
/// `sync.pipelines[0]...`.
///
/// # Errors
///
/// What is wrong with it.
pub fn parse_pipeline(data: &str) -> Result<Pipeline, String> {
    let data = data.trim();
    if !data.starts_with('{') || json::parse(data).is_err() {
        return Err("the pipeline is not a JSON object".into());
    }
    let doc = format!("{{\"sync\": {{\"state_dir\": \".\", \"pipelines\": [{data}]}}}}");
    let c = akit_config::from_json(&doc, None).map_err(|e| e.to_string())?;
    c.sync
        .and_then(|s| s.pipelines.into_iter().next())
        .ok_or_else(|| "the pipeline is not a JSON object".into())
}
