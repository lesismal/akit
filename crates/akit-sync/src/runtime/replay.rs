//! Replaying dead letters (I196, fit's `ReplayDeadLetters`, its I189): the records of a
//! `dead_letters` sink's letters written to the sinks they failed at again, once the cause is
//! fixed, while the pipeline is stopped, so that the replay is the sinks' only writer and nothing
//! in the runtime's queue or checkpoint changes; those written are dropped from the file.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use akit_observe::logger::Level;

use super::control::CtlError;
use super::{Pipe, Runtime, Status};
use crate::connector::{Ctx, lock};
use crate::deadletters::{DeadLetterError, Stored};
use crate::record::Record;

/// What a replay of dead letters did (fit's `Replay`).
#[derive(Debug, Clone, PartialEq)]
pub struct Replay {
    /// The dead letters written to their sinks, and dropped.
    pub replayed: Vec<u64>,
    /// Those that failed again, or could not be replayed, and are kept.
    pub failed: Vec<ReplayFailure>,
    /// The pipeline's status, started again.
    pub status: Status,
}

/// A dead letter a replay did not write (fit's `ReplayFailure`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayFailure {
    /// The letter's id.
    pub id: u64,
    /// Why.
    pub error: String,
}

impl Replay {
    /// Appends the replay's compact JSON, as Go's `encoding/json` writes fit's `Replay`.
    pub fn append_json(&self, b: &mut String) {
        b.push_str("{\"replayed\":[");
        let ids: Vec<String> = self.replayed.iter().map(u64::to_string).collect();
        b.push_str(&ids.join(","));
        b.push(']');
        if !self.failed.is_empty() {
            b.push_str(",\"failed\":[");
            for (i, f) in self.failed.iter().enumerate() {
                if i > 0 {
                    b.push(',');
                }
                b.push_str("{\"id\":");
                b.push_str(&f.id.to_string());
                b.push_str(",\"error\":");
                crate::json::append_string(b, &f.error);
                b.push('}');
            }
            b.push(']');
        }
        b.push_str(",\"status\":");
        self.status.append_json(b);
        b.push('}');
    }
}

impl Runtime {
    /// Writes the records of the dead letters of the pipeline `name` that `ids` names, every one
    /// when `None`, to the sinks they failed at again, and drops those written (fit's
    /// `ReplayDeadLetters`). A record a sink failed is written to that sink alone, as the
    /// transforms made it; one a transform failed goes through the transforms again, and what
    /// they make to every sink. The pipeline is stopped meanwhile, writing what it holds and its
    /// checkpoint first, and started again after, one stopped included. A write is tried as the
    /// pipeline's `retry` says; a letter still failing, or whose sink the pipeline no longer has,
    /// is kept and reported. A replay writes the record as it was: a later change of its key
    /// that reached the sink is overwritten. It blocks for the writes: a caller on an I/O thread
    /// hands it to the logical pool; `ctx` ends it, the letters not written kept.
    ///
    /// # Errors
    ///
    /// As [`dead_letters`](Runtime::dead_letters), or the file not written.
    pub fn replay_dead_letters(
        &self,
        ctx: &Ctx,
        name: &str,
        ids: Option<&[u64]>,
    ) -> Result<Replay, DeadLetterError> {
        let mut pipes = lock(&self.pipes);
        let p = pipes
            .get(name)
            .map(|r| Arc::clone(&r.pipe))
            .ok_or_else(|| DeadLetterError::NoPipeline(name.to_owned()))?;
        let dl = p
            .modules
            .dead_letters
            .clone()
            .ok_or_else(|| DeadLetterError::NoDeadLetters(name.to_owned()))?;
        let st = dl.store().map_err(DeadLetterError::Failed)?;
        let (letters, missing) = st.pick(ids);
        let mut replayed = Vec::new();
        let mut failed: Vec<ReplayFailure> = missing
            .into_iter()
            .map(|id| ReplayFailure {
                id,
                error: "no such dead letter".into(),
            })
            .collect();
        let mut res = Ok(());
        if !letters.is_empty() {
            let r = self.restart(&mut pipes, name, false, |np| {
                let (done, not) = np.replay(ctx, &letters);
                let kept = not.len();
                failed.extend(not);
                let n = st.remove(&done).map_err(CtlError::Failed);
                np.dead_letter_meter().replayed.fetch_add(
                    u64::try_from(done.len()).unwrap_or(u64::MAX),
                    Ordering::Relaxed,
                );
                replayed.extend_from_slice(&done);
                let n = n?;
                np.log(
                    Level::Info,
                    &format!("{n} dead letters replayed and dropped, {kept} kept"),
                );
                Ok(())
            });
            res = r
                .map(|_| ())
                .map_err(|e| DeadLetterError::Failed(e.to_string()));
        }
        failed.sort_by_key(|f| f.id);
        let status = pipes
            .get(name)
            .map_or_else(|| p.status(), |r| r.pipe.status());
        drop(pipes);
        res.map(|()| Replay {
            replayed,
            failed,
            status,
        })
    }
}

impl Pipe {
    /// Writes `letters`' records, as [`Runtime::replay_dead_letters`] says, while the pipeline
    /// is stopped; returns the ids of those written and those not.
    fn replay(&self, ctx: &Ctx, letters: &[Stored]) -> (Vec<u64>, Vec<ReplayFailure>) {
        let mut why: Vec<Option<String>> = vec![None; letters.len()];
        let mut per_sink: Vec<Vec<(Arc<Record>, usize)>> = vec![Vec::new(); self.cfg.sinks.len()];
        let mut through = Vec::new();
        let mut through_of = Vec::new();
        let lineage = lock(&self.store).lineage.clone();
        for (i, l) in letters.iter().enumerate() {
            let (d, rec) = l.letter();
            let Some(mut rec) = rec else {
                set(&mut why, i, "not a dead letter: it holds no record".into());
                continue;
            };
            // As the dispatcher hands records to the sinks.
            rec.pipeline = Some(Arc::from(self.cfg.name.as_str()));
            rec.lineage = lineage.as_deref().filter(|l| !l.is_empty()).map(Arc::from);
            if d.at.starts_with("transform ") {
                through.push(Arc::new(rec));
                through_of.push(i);
            } else if let Some(sink) = d.at.strip_prefix("sink ") {
                match self.cfg.sinks.iter().position(|s| s.name == sink) {
                    Some(k) => {
                        if let Some(v) = per_sink.get_mut(k) {
                            v.push((Arc::new(rec), i));
                        }
                    }
                    None => set(
                        &mut why,
                        i,
                        format!("the pipeline has no {} any more", d.at),
                    ),
                }
            } else {
                set(
                    &mut why,
                    i,
                    format!(
                        "it failed at {:?}, which is not a sink or a transform",
                        d.at
                    ),
                );
            }
        }
        if !through.is_empty() {
            let staged = {
                let mut ts = lock(&self.modules.transforms);
                crate::stages::run(&mut ts, through)
            };
            for (j, letter) in through_of.iter().enumerate() {
                if let Some((t, e)) = staged.errs.get(j).cloned().flatten() {
                    let module = self.cfg.transforms.get(t).map_or("", |m| m.name());
                    set(&mut why, *letter, format!("transform {t} ({module}): {e}"));
                }
            }
            for (src, rec) in staged.outs {
                let Some(letter) = through_of.get(src).copied() else {
                    continue;
                };
                if why.get(letter).is_some_and(Option::is_some) {
                    continue;
                }
                for s in &mut per_sink {
                    s.push((Arc::clone(&rec), letter));
                }
            }
        }
        for (s, recs) in per_sink.into_iter().enumerate() {
            self.replay_to(ctx, s, &recs, &mut why);
        }
        let mut done = Vec::new();
        let mut failed = Vec::new();
        for (l, w) in letters.iter().zip(why) {
            match w {
                None => done.push(l.id),
                Some(error) => failed.push(ReplayFailure { id: l.id, error }),
            }
        }
        (done, failed)
    }

    /// Writes `recs` to sink `s` in batches as its config bounds them, trying each as the
    /// pipeline's `retry` says; a record still failing sets `why` of its letter (fit's
    /// `replayTo`).
    pub(crate) fn replay_to(
        &self,
        ctx: &Ctx,
        s: usize,
        mut recs: &[(Arc<Record>, usize)],
        why: &mut [Option<String>],
    ) {
        let (Some(cfg), Some(sink)) = (self.cfg.sinks.get(s), self.modules.sinks.get(s)) else {
            return;
        };
        let meter = self.sink_meter(s);
        while !recs.is_empty() {
            let (mut n, mut size) = (0usize, 0u64);
            while let Some((r, _)) = recs.get(n) {
                let sz = u64::try_from(r.size()).unwrap_or(u64::MAX);
                if n >= cfg.records() || (n > 0 && size.saturating_add(sz) > cfg.bytes()) {
                    break;
                }
                size = size.saturating_add(sz);
                n = n.saturating_add(1);
            }
            let batch = recs.get(..n).unwrap_or_default();
            let list: Vec<Arc<Record>> = batch.iter().map(|(r, _)| Arc::clone(r)).collect();
            let bytes = |b: &[(Arc<Record>, usize)]| {
                b.iter()
                    .map(|(r, _)| u64::try_from(r.size()).unwrap_or(u64::MAX))
                    .fold(0u64, u64::saturating_add)
            };
            let (mut i, mut attempt) = (0usize, 1usize);
            while i < n {
                if ctx.is_done() {
                    for (_, l) in batch.get(i..).unwrap_or_default() {
                        if let Some(w) = why.get_mut(*l) {
                            *w = Some("the replay was interrupted".into());
                        }
                    }
                    break;
                }
                let res = sink.write(ctx, list.get(i..).unwrap_or_default());
                let left = n.saturating_sub(i);
                let mut err = match res {
                    Ok(()) => {
                        if let Some(m) = meter {
                            let b = batch.get(i..).unwrap_or_default();
                            m.wrote(b.len(), bytes(b), false);
                        }
                        break;
                    }
                    Err(e) => e,
                };
                let ix = err.index.filter(|ix| *ix < left).unwrap_or(0);
                if let Some(m) = meter {
                    let b = batch.get(i..i.saturating_add(ix)).unwrap_or_default();
                    m.wrote(b.len(), bytes(b), true);
                }
                if ix > 0 {
                    i = i.saturating_add(ix);
                    attempt = 1;
                }
                err.index = None;
                if attempt < self.cfg.attempts() && !err.permanent && !ctx.is_done() {
                    if let Some(m) = meter {
                        m.retried();
                    }
                    // Ended by ctx, the loop's check says so.
                    let _ = ctx.sleep(self.cfg.backoff(attempt));
                    attempt = attempt.saturating_add(1);
                    continue;
                }
                if let Some((_, l)) = batch.get(i)
                    && let Some(w) = why.get_mut(*l)
                {
                    *w = Some(format!("sink {}: {err}", cfg.name));
                }
                if let Some(m) = meter {
                    m.failed();
                }
                i = i.saturating_add(1);
                attempt = 1;
            }
            recs = recs.get(n..).unwrap_or_default();
        }
    }
}

/// Sets why letter `i` was not replayed.
fn set(why: &mut [Option<String>], i: usize, msg: String) {
    if let Some(w) = why.get_mut(i) {
        *w = Some(msg);
    }
}
