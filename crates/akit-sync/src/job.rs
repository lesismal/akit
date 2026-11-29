//! Batch jobs (I174, fit's `sync/job.go`, its I167): a pipeline of mode `once` is a job. Its
//! progress is kept in the checkpoint (`job`, byte for byte fit's), its source's snapshot read in
//! chunks where the source is a [`Chunker`], `job.max_parallel` at a time, and, with a schedule,
//! it starts again.
//!
//! The job's position, when its source is split, is fit's: `{"done": "0-41,43", "at": [{"chunk":
//! 42, "from": <the chunk's position>}]}`, the chunks done as ranges of their indexes and where
//! each chunk under way is at, as of the record that carries it. The chunks' readers emit through
//! one lock, each holding its last record back until the next is read, so that a chunk's last
//! record carries the position that marks it done; a position goes on that record and on one in
//! every [`POSITION_EVERY`]. Since the watermark passes a record only once every record emitted
//! before it is acknowledged, a saved position never claims a chunk, or a record within one, that
//! a sink lacks.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, SystemTime};

use crate::connector::{Chunk, Chunker, Ctx, MAX_CHUNKS, Stopped, lock};
use crate::json::{self, Kind, Node};
use crate::record::{Record, Tx};
use crate::value::Time;

/// A job's progress, as its checkpoint keeps it (`job`, fit's `Progress`) and the status shows
/// it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Progress {
    /// When the job began, its first run if it was resumed.
    pub started: Time,
    /// When it ended, every record acknowledged; `None` until then. The next run of a finished
    /// job is a new job.
    pub finished: Option<Time>,
    /// The source's records read; after a restart, those past the checkpoint count again when
    /// read again.
    pub read: i64,
    /// The source's records every sink acknowledged (one a transform dropped among them), as of
    /// the saved position.
    pub written: i64,
    /// The source's records `on_error` skipped or wrote to the dead letter sink.
    pub failed: i64,
    /// The records the source reckons its chunks hold, 0 when it cannot tell.
    pub rows: i64,
    /// How long the rest should take at the rate of the run under way, as Go writes a duration
    /// (`1m30s`); empty when it cannot be told.
    pub eta: String,
    /// The chunks whose every record is acknowledged.
    pub chunks_done: usize,
    /// The plan of a snapshot split in chunks.
    pub chunks: Vec<Chunk>,
}

/// As Go writes a `json.RawMessage`: compacted, HTML escaped; `null` when it is not JSON.
fn append_raw(b: &mut String, raw: &str) {
    b.push_str(&json::escape_html(
        &json::compact(raw).unwrap_or_else(|_| "null".into()),
    ));
}

fn int(b: &mut String, name: &str, v: i64) {
    b.push_str(",\"");
    b.push_str(name);
    b.push_str("\":");
    b.push_str(&v.to_string());
}

impl Progress {
    /// Appends the progress's compact JSON, as Go's `encoding/json` writes fit's `Progress`.
    pub(crate) fn append_json(&self, b: &mut String) {
        b.push_str("{\"started\":\"");
        json::append_time(b, &self.started);
        b.push('"');
        if let Some(f) = &self.finished {
            b.push_str(",\"finished\":\"");
            json::append_time(b, f);
            b.push('"');
        }
        int(b, "read", self.read);
        int(b, "written", self.written);
        int(b, "failed", self.failed);
        if self.rows != 0 {
            int(b, "rows", self.rows);
        }
        if !self.eta.is_empty() {
            b.push_str(",\"eta\":");
            json::append_string(b, &self.eta);
        }
        if self.chunks_done != 0 {
            int(
                b,
                "chunks_done",
                i64::try_from(self.chunks_done).unwrap_or(i64::MAX),
            );
        }
        if !self.chunks.is_empty() {
            b.push_str(",\"chunks\":[");
            for (i, c) in self.chunks.iter().enumerate() {
                if i > 0 {
                    b.push(',');
                }
                b.push('{');
                let mut first = true;
                let mut sep = |b: &mut String| {
                    if !first {
                        b.push(',');
                    }
                    first = false;
                };
                if !c.namespace.is_empty() {
                    sep(b);
                    b.push_str("\"namespace\":");
                    json::append_string(b, &c.namespace);
                }
                for (name, v) in [("lo", &c.lo), ("hi", &c.hi)] {
                    if let Some(raw) = v.as_deref().filter(|r| !r.is_empty()) {
                        sep(b);
                        b.push('"');
                        b.push_str(name);
                        b.push_str("\":");
                        append_raw(b, raw);
                    }
                }
                if c.rows != 0 {
                    sep(b);
                    b.push_str("\"rows\":");
                    b.push_str(&c.rows.to_string());
                }
                b.push('}');
            }
            b.push(']');
        }
        b.push('}');
    }

    /// Reads the progress from `n`, a node of `src`, as Go's `json.Unmarshal` reads fit's
    /// `Progress`: names in any case, members it does not know ignored, `null` leaving a member
    /// as it is.
    pub(crate) fn read(src: &str, n: &Node) -> Result<Progress, String> {
        let Kind::Obj(members) = &n.kind else {
            return Err("job: not an object".into());
        };
        let mut p = Progress::default();
        for (k, v) in members {
            let key = k.to_ascii_lowercase();
            if matches!(v.kind, Kind::Null) {
                continue;
            }
            let bad = || format!("job.{k}: of the wrong type");
            match key.as_str() {
                "started" | "finished" => {
                    let Kind::Str(s) = &v.kind else {
                        return Err(bad());
                    };
                    let t = json::parse_time(s).map_err(|e| format!("job.{k}: {e}"))?;
                    if key == "started" {
                        p.started = t;
                    } else {
                        p.finished = Some(t);
                    }
                }
                "read" => p.read = read_int(src, v).ok_or_else(bad)?,
                "written" => p.written = read_int(src, v).ok_or_else(bad)?,
                "failed" => p.failed = read_int(src, v).ok_or_else(bad)?,
                "rows" => p.rows = read_int(src, v).ok_or_else(bad)?,
                "chunks_done" => {
                    p.chunks_done = read_int(src, v)
                        .and_then(|n| usize::try_from(n).ok())
                        .ok_or_else(bad)?;
                }
                "eta" => {
                    let Kind::Str(s) = &v.kind else {
                        return Err(bad());
                    };
                    p.eta.clone_from(s);
                }
                "chunks" => {
                    let Kind::Arr(items) = &v.kind else {
                        return Err(bad());
                    };
                    if items.len() > MAX_CHUNKS {
                        return Err(format!(
                            "job.chunks: {} chunks, past the {MAX_CHUNKS} allowed",
                            items.len()
                        ));
                    }
                    for it in items {
                        p.chunks.push(read_chunk(src, it)?);
                    }
                }
                _ => {}
            }
        }
        Ok(p)
    }
}

fn read_int(src: &str, v: &Node) -> Option<i64> {
    match v.kind {
        Kind::Num => v.raw(src).parse().ok(),
        _ => None,
    }
}

fn read_chunk(src: &str, n: &Node) -> Result<Chunk, String> {
    let Kind::Obj(members) = &n.kind else {
        if matches!(n.kind, Kind::Null) {
            return Ok(Chunk::default());
        }
        return Err("job.chunks: a chunk is not an object".into());
    };
    let mut c = Chunk::default();
    for (k, v) in members {
        let bad = || format!("job.chunks.{k}: of the wrong type");
        match k.to_ascii_lowercase().as_str() {
            "namespace" => match &v.kind {
                Kind::Str(s) => c.namespace.clone_from(s),
                Kind::Null => {}
                _ => return Err(bad()),
            },
            "lo" | "hi" => {
                let raw = (!matches!(v.kind, Kind::Null))
                    .then(|| json::compact(v.raw(src)))
                    .transpose()?;
                if k.eq_ignore_ascii_case("lo") {
                    c.lo = raw;
                } else {
                    c.hi = raw;
                }
            }
            "rows" => match v.kind {
                Kind::Null => {}
                _ => c.rows = read_int(src, v).ok_or_else(bad)?,
            },
            _ => {}
        }
    }
    Ok(c)
}

/// How many records a chunked job emits between two that carry its position, besides each
/// chunk's last (fit's `positionEvery`).
pub(crate) const POSITION_EVERY: usize = 100;

/// Appends the indexes set in `done` as ranges: `0-41,43`.
pub(crate) fn append_ranges(b: &mut String, done: &[bool]) {
    let mut first = true;
    let mut i = 0usize;
    while i < done.len() {
        if !done.get(i).copied().unwrap_or(false) {
            i = i.saturating_add(1);
            continue;
        }
        let mut j = i;
        while done.get(j.saturating_add(1)).copied().unwrap_or(false) {
            j = j.saturating_add(1);
        }
        if !first {
            b.push(',');
        }
        first = false;
        b.push_str(&i.to_string());
        if j > i {
            b.push('-');
            b.push_str(&j.to_string());
        }
        i = j.saturating_add(1);
    }
}

/// Calls `f` with each index `s` names, as fit's `forRanges`: an index it cannot read is `None`,
/// and ends the walk.
pub(crate) fn for_ranges(s: &str, mut f: impl FnMut(Option<usize>)) {
    if s.is_empty() {
        return;
    }
    for part in s.split(',') {
        let (a, b) = match part.split_once('-') {
            Some((a, b)) => (a, Some(b)),
            None => (part, None),
        };
        let lo = atoi(a);
        let hi = match b {
            Some(b) => atoi(b),
            None => lo,
        };
        let (Some(lo), Some(hi)) = (lo, hi) else {
            f(None);
            return;
        };
        if hi < lo || hi.saturating_sub(lo) > i64::try_from(MAX_CHUNKS).unwrap_or(i64::MAX) {
            f(None);
            return;
        }
        let mut i = lo;
        while i <= hi {
            f(usize::try_from(i).ok());
            i = i.saturating_add(1);
        }
    }
}

/// Go's `strconv.Atoi`: an optional sign, then decimal digits.
fn atoi(s: &str) -> Option<i64> {
    let d = s.strip_prefix(['+', '-']).unwrap_or(s);
    if d.is_empty() || !d.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// How many indexes `s` names.
pub(crate) fn count_ranges(s: &str) -> usize {
    let mut n = 0usize;
    for_ranges(s, |_| n = n.saturating_add(1));
    n
}

/// The chunks a job's position says are done, as ranges (`done`); `None` when it is not one.
pub(crate) fn done_of(pos: &str) -> Option<String> {
    let n = json::parse(pos).ok()?;
    let Kind::Obj(members) = &n.kind else {
        return None;
    };
    members
        .iter()
        .rev()
        .find(|(k, _)| k.eq_ignore_ascii_case("done"))
        .and_then(|(_, v)| match &v.kind {
            Kind::Str(s) => Some(s.clone()),
            _ => None,
        })
}

/// The writer of `n` a record without a reader's lane goes to (fit's `laneOf`): by its key's
/// hash (FNV-1a of its canonical JSON), so that a key always goes to the same one, or by its
/// sequence when it has no key.
pub(crate) fn lane_of(rec: &Record, seq: u64, n: usize, buf: &mut String) -> usize {
    if n <= 1 {
        return 0;
    }
    let n64 = u64::try_from(n).unwrap_or(1);
    if rec.key.is_null() {
        return usize::try_from(seq.checked_rem(n64).unwrap_or(0)).unwrap_or(0);
    }
    buf.clear();
    if rec.key.append_json(buf).is_err() {
        return 0;
    }
    let mut h: u64 = 14_695_981_039_346_656_037;
    for c in buf.bytes() {
        h = (h ^ u64::from(c)).wrapping_mul(1_099_511_628_211);
    }
    usize::try_from(h.checked_rem(n64).unwrap_or(0)).unwrap_or(0)
}

/// The time a runtime's schedules go by (fit's `Clock`); tests give a fake one.
pub trait Clock: Send + Sync {
    /// Now.
    fn now(&self) -> SystemTime;

    /// Waits `d`, or until `stop` is done, and reports whether `d` passed.
    fn wait(&self, d: Duration, stop: &Ctx) -> bool;
}

/// The system's clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }

    fn wait(&self, d: Duration, stop: &Ctx) -> bool {
        stop.sleep(d)
    }
}

/// `t` as a [`Time`] in UTC.
pub(crate) fn time_of(t: SystemTime) -> Time {
    match t.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(d) => Time::utc(
            i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
            d.subsec_nanos(),
        ),
        Err(e) => {
            let d = e.duration();
            let secs = i64::try_from(d.as_secs()).unwrap_or(i64::MAX);
            if d.subsec_nanos() == 0 {
                Time::utc(secs.saturating_neg(), 0)
            } else {
                Time::utc(
                    secs.saturating_neg().saturating_sub(1),
                    1_000_000_000u32.saturating_sub(d.subsec_nanos()),
                )
            }
        }
    }
}

/// What a chunked job's readers share: the chunks done, where each under way is, the next to
/// take, and the records since the last that carried the job's position.
struct ChunkState {
    done: Vec<bool>,
    at: BTreeMap<usize, String>,
    next: usize,
    since: usize,
}

/// The readers of a job's chunks (fit's `chunkRun`).
pub(crate) struct ChunkRun<'a> {
    c: &'a dyn Chunker,
    plan: &'a [Chunk],
    emit: &'a (dyn Fn(Record, usize) -> Result<(), Stopped> + Sync),
    st: Mutex<ChunkState>,
}

impl<'a> ChunkRun<'a> {
    /// The readers of `plan`, handing records to `emit` with the reader's lane (1 for the
    /// first), resumed from the job's position `from`.
    pub(crate) fn new(
        c: &'a dyn Chunker,
        plan: &'a [Chunk],
        from: Option<&str>,
        emit: &'a (dyn Fn(Record, usize) -> Result<(), Stopped> + Sync),
    ) -> Result<ChunkRun<'a>, String> {
        let mut st = ChunkState {
            done: vec![false; plan.len()],
            at: BTreeMap::new(),
            next: 0,
            since: 0,
        };
        if let Some(pos) = from {
            resume(&mut st, pos, plan.len())?;
        }
        Ok(ChunkRun {
            c,
            plan,
            emit,
            st: Mutex::new(st),
        })
    }

    /// Reads the chunks not done, `parallel` at a time, each reader on a thread of its own, until
    /// they are all read or one fails; `ctx` done stops them.
    pub(crate) fn run(&self, ctx: &Ctx, parallel: usize) -> Result<(), String> {
        let readers = parallel
            .clamp(1, akit_config::sync::MAX_PARALLEL)
            .min(self.plan.len());
        let ctx = ctx.child();
        let first: Mutex<Option<String>> = Mutex::new(None);
        let fail = |e: String| {
            lock(&first).get_or_insert(e);
            ctx.cancel();
        };
        thread::scope(|s| {
            for g in 0..readers {
                let (ctx, fail) = (&ctx, &fail);
                let spawned = thread::Builder::new()
                    .name(format!("akit-sync-chunk-{g}"))
                    .spawn_scoped(s, move || {
                        while let Some((i, from)) = self.take() {
                            if ctx.is_done() {
                                return;
                            }
                            if let Err(e) = self.read(ctx, i, from.as_deref(), g.saturating_add(1))
                            {
                                fail(e);
                                return;
                            }
                        }
                    });
                if let Err(e) = spawned {
                    fail(format!("starting a chunk's reader: {e}"));
                    break;
                }
            }
        });
        ctx.cancel();
        match lock(&first).take() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// The next chunk to read, and where from.
    fn take(&self) -> Option<(usize, Option<String>)> {
        let mut st = lock(&self.st);
        while st.next < self.plan.len() && st.done.get(st.next).copied().unwrap_or(false) {
            st.next = st.next.saturating_add(1);
        }
        if st.next >= self.plan.len() {
            return None;
        }
        let i = st.next;
        st.next = st.next.saturating_add(1);
        let from = st.at.get(&i).cloned();
        Some((i, from))
    }

    /// Reads chunk `i` from `from`, holding each record back until the next.
    fn read(&self, ctx: &Ctx, i: usize, from: Option<&str>, lane: usize) -> Result<(), String> {
        let Some(chunk) = self.plan.get(i) else {
            return Ok(());
        };
        let mut held: Option<Record> = None;
        let mut emit = |mut rec: Record| -> Result<(), Stopped> {
            if let Some(h) = held.take() {
                self.pass(i, Some(h), false, lane)?;
            }
            rec.tx = Tx::default();
            held = Some(rec);
            Ok(())
        };
        self.c.read_chunk(ctx, chunk, from, &mut emit)?;
        self.pass(i, held, true, lane).map_err(|e| e.to_string())
    }

    /// Emits `rec`, of chunk `i`, its last when `last` is true, `None` when the chunk had none,
    /// with the job's position when it is due. Emitting under the lock keeps the positions in the
    /// order of the records.
    fn pass(&self, i: usize, rec: Option<Record>, last: bool, lane: usize) -> Result<(), Stopped> {
        let mut st = lock(&self.st);
        if last {
            if let Some(d) = st.done.get_mut(i) {
                *d = true;
            }
            st.at.remove(&i);
        } else if let Some(p) = rec.as_ref().and_then(|r| r.position.clone()) {
            st.at.insert(i, p);
        }
        let Some(mut rec) = rec else {
            return Ok(());
        };
        st.since = st.since.saturating_add(1);
        if last || st.since >= POSITION_EVERY {
            rec.position = Some(position(&st));
            st.since = 0;
        } else {
            rec.position = None;
        }
        (self.emit)(rec, lane)
    }
}

/// The job's position as of the records emitted so far.
fn position(st: &ChunkState) -> String {
    let mut b = String::from("{\"done\":\"");
    append_ranges(&mut b, &st.done);
    b.push('"');
    if !st.at.is_empty() {
        b.push_str(",\"at\":[");
        for (k, (i, from)) in st.at.iter().enumerate() {
            if k > 0 {
                b.push(',');
            }
            b.push_str("{\"chunk\":");
            b.push_str(&i.to_string());
            b.push_str(",\"from\":");
            b.push_str(from);
            b.push('}');
        }
        b.push(']');
    }
    b.push('}');
    b
}

/// Takes the chunks done, and where those under way are, from `pos` (fit's `chunkRun.resume`).
fn resume(st: &mut ChunkState, pos: &str, planned: usize) -> Result<(), String> {
    let n = json::parse(pos).map_err(|e| format!("the job's checkpoint {pos}: {e}"))?;
    let Kind::Obj(members) = &n.kind else {
        return Err(format!("the job's checkpoint {pos}: not an object"));
    };
    let mut bad = false;
    for (k, v) in members {
        match (k.to_ascii_lowercase().as_str(), &v.kind) {
            (_, Kind::Null) => {}
            ("done", Kind::Str(s)) => for_ranges(s, |i| match i.and_then(|i| st.done.get_mut(i)) {
                Some(d) => *d = true,
                None => bad = true,
            }),
            ("at", Kind::Arr(items)) => {
                for it in items {
                    let (chunk, from) = chunk_at(pos, it)?;
                    match chunk {
                        Some(c) if c < planned => {
                            if let Some(f) = from {
                                st.at.insert(c, f);
                            } else {
                                st.at.remove(&c);
                            }
                        }
                        _ => bad = true,
                    }
                }
            }
            ("done" | "at", _) => {
                return Err(format!(
                    "the job's checkpoint {pos}: {k}: of the wrong type"
                ));
            }
            _ => {}
        }
    }
    if bad {
        return Err(format!(
            "the job's checkpoint {pos} names chunks past the {planned} planned"
        ));
    }
    Ok(())
}

/// A member of a job's position's `at`: the chunk, and where it is at.
fn chunk_at(pos: &str, n: &Node) -> Result<(Option<usize>, Option<String>), String> {
    let wrong = || format!("the job's checkpoint {pos}: at: of the wrong type");
    let Kind::Obj(members) = &n.kind else {
        return Err(wrong());
    };
    let mut chunk = Some(0usize);
    let mut from = None;
    for (k, v) in members {
        match k.to_ascii_lowercase().as_str() {
            "chunk" => match v.kind {
                Kind::Null => {}
                Kind::Num => {
                    chunk = v
                        .raw(pos)
                        .parse::<i64>()
                        .map_err(|_| wrong())
                        .map(|c| usize::try_from(c).ok())?;
                }
                _ => return Err(wrong()),
            },
            "from" => {
                from = (!matches!(v.kind, Kind::Null))
                    .then(|| json::compact(v.raw(pos)))
                    .transpose()?;
            }
            _ => {}
        }
    }
    Ok((chunk, from))
}

/// The job's ETA: `left` records at `rate` a second, rounded to the second, as Go's
/// `Duration.String`; empty when it cannot be told.
pub(crate) fn eta(left: i64, rate: f64) -> String {
    if left <= 0 || rate.is_nan() || rate <= 0.0 || !rate.is_finite() {
        return String::new();
    }
    #[allow(clippy::cast_precision_loss)]
    let secs = (left as f64 / rate).round();
    if !secs.is_finite() || secs > 1e12 {
        return String::new();
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let d = Duration::from_secs(secs as u64);
    akit_config::duration::format(d)
}

/// The pipeline's job, as its runtime holds it: the progress and, while it waits for its
/// schedule, the next time.
#[derive(Debug, Default)]
pub(crate) struct JobState {
    pub(crate) progress: Option<Progress>,
    pub(crate) next: Option<Time>,
}

#[cfg(test)]
mod tests;
