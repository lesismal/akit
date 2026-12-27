//! The client's manager (I153, fit's `bittorrent/manage.go`): a thread of the role's own that
//! looks at what the client's events noted (completions, seed limits, checks ended, a magnet
//! link's metadata), at the queue and the disk, and at `watch_dir` when its interval came, and
//! saves the state when something changed. Each event wakes it, so that what follows one (the
//! next queued torrent starting) does not wait; each API call that changes the list (an add, a
//! pause, a removal, a reorder) applies the queue and the disk itself. With no event it looks
//! every second, as fit's manager does, for what has none: the disk's free space, `watch_dir`,
//! the schedules of `alt_speed`.
//!
//! The queue goes by the list's order: past `max_active_downloads` (or `max_active_seeds`) a
//! torrent is held paused, `queued`, and the first held starts when one finishes, is paused or
//! removed; a torrent fetching a magnet link's metadata or checking its data counts as
//! downloading. A download starts only when its directory's disk has what it still has to
//! download and `min_free_bytes` more free (those started in the same look reserving theirs, by
//! directory); one downloading is held, `disk`, once less than `min_free_bytes` is left, and
//! starts again by itself once the space is there. Seeds are never held for the disk. Which
//! torrents are held is not saved but worked out again at start (fit's decisions 7 and 9 of
//! I198).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use akio_bittorrent::client::{Torrent, TorrentStatus};

use super::{Run, SaverMsg, Shared, lock};

/// How often the manager looks with no event: fit's second.
pub(crate) const LOOK: Duration = Duration::from_secs(1);

/// Why the role holds a torrent paused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Hold {
    /// It is not held.
    #[default]
    None,
    /// Past `max_active_downloads` or `max_active_seeds`.
    Queue,
    /// Short of disk space.
    Disk,
}

impl Hold {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Hold::None => "",
            Hold::Queue => "queued",
            Hold::Disk => "disk",
        }
    }
}

/// The space free for a process that is not root on the file system of `dir`, or of its nearest
/// ancestor that is there; `None` where it cannot be told. May block: the manager's thread or an
/// API call's.
fn free_space(dir: &Path) -> Option<u64> {
    let mut p = Some(dir);
    while let Some(d) = p {
        if d.exists() {
            return akio_sys::fs::space(d).ok().map(|s| s.available);
        }
        p = d.parent();
    }
    None
}

fn paused(t: &Torrent) -> bool {
    t.stats().status == TorrentStatus::Paused
}

impl Run {
    /// Holds and starts the torrents as the queue and the disk say. Whether a torrent's hold
    /// changed.
    pub(crate) fn schedule(&mut self) -> bool {
        let l = self.cfg.limits_or_default();
        let (max_dl, max_seed, min_free) =
            (l.max_active_downloads, l.max_active_seeds, l.free_bytes());
        let (mut dl, mut seeds) = (0usize, 0usize);
        // What the downloads started in this look will still write, by directory.
        let mut reserved: Vec<(PathBuf, u64)> = Vec::new();
        let mut changed = false;
        for r in &mut self.recs {
            let Some(t) = r.torrent.clone() else { continue };
            if r.entry.paused {
                if !paused(&t) {
                    t.pause();
                }
                changed |= r.held != Hold::None;
                r.held = Hold::None;
                continue;
            }
            let st = t.stats();
            let running = st.status != TorrentStatus::Paused;
            let complete = st.pieces_total > 0 && st.pieces_have == st.pieces_total;
            // A torrent bt_stream added on the fly has a viewer waiting: it is not queued and
            // takes no slot (max_temporary and max_temporary_bytes bound such torrents), but
            // the disk check holds it as any other (fit's).
            let queued = !r.entry.temporary();
            let mut hold = Hold::None;
            let mut msg = String::new();
            if complete {
                if queued && max_seed > 0 && seeds >= max_seed {
                    hold = Hold::Queue;
                } else if queued {
                    seeds = seeds.saturating_add(1);
                }
            } else if queued && max_dl > 0 && dl >= max_dl {
                hold = Hold::Queue;
            } else {
                let dir = PathBuf::from(&r.entry.dir);
                if let Some(free) = free_space(&dir) {
                    if running {
                        if free < min_free {
                            hold = Hold::Disk;
                            msg = format!(
                                "the disk of {} has {free} bytes free, less than min_free_bytes, \
                                 {min_free}",
                                dir.display()
                            );
                        }
                    } else {
                        let res: u64 = reserved
                            .iter()
                            .filter(|(d, _)| *d == dir)
                            .map(|(_, n)| *n)
                            .sum();
                        let need = st.bytes_left.saturating_add(min_free).saturating_add(res);
                        if free < need {
                            hold = Hold::Disk;
                            msg = format!(
                                "the disk of {} has {free} bytes free, short of the {} still to \
                                 download and min_free_bytes, {min_free}",
                                dir.display(),
                                st.bytes_left
                            );
                        } else {
                            reserved.push((dir, st.bytes_left));
                        }
                    }
                }
                if hold == Hold::None && queued {
                    dl = dl.saturating_add(1);
                }
            }
            if hold == Hold::None && !running {
                t.resume();
            } else if hold != Hold::None && running {
                t.pause();
            }
            changed |= r.held != hold;
            r.held = hold;
            r.hold_msg = msg;
        }
        changed
    }
}

impl Shared {
    /// The manager's look: what the events noted, the queue and the disk,
    /// `watch_dir` when its interval came (or `force`), and the state saved when it changed.
    pub(crate) fn look(&self, force: bool) {
        let notes = std::mem::take(&mut *lock(&self.notes));
        let all = self.overflow.swap(false, Ordering::Relaxed);
        let rescan = {
            let mut g = lock(&self.run);
            let Some(run) = g.as_mut() else { return };
            let (mut changed, rescan) = run.take_notes(notes, all || force);
            // The temporary torrents no stream has read for their linger (I155).
            changed |= run.remove_lingered(&self.streams, &self.meters);
            run.apply_alt();
            run.schedule();
            let now = Instant::now();
            if force || now >= run.watch.next {
                run.watch.next = now.checked_add(run.cfg.watch()).unwrap_or(now);
                changed |= super::watch::look(run);
            }
            if changed {
                let _ = run.save();
            }
            // The events of what changed, and the metrics' look (I157).
            run.note_states();
            run.account(&mut lock(&self.meters));
            rescan
        };
        if !rescan.is_empty() {
            let key = akit_media::library::key(&self.engine);
            for name in rescan {
                match akit_media::library::lookup(key, &name) {
                    Some(lib) => {
                        if !lib.rescan() {
                            akit_observe::logger::log(
                                akit_observe::logger::Logger::Server,
                                akit_observe::logger::Level::Debug,
                                format_args!("media library {name}: a scan is already waiting"),
                            );
                        }
                    }
                    None => {
                        akit_observe::logger::log(
                            akit_observe::logger::Logger::Server,
                            akit_observe::logger::Level::Warn,
                            format_args!("media library {name} is not running: it is not scanned"),
                        );
                    }
                }
            }
        }
    }
}

/// The manager's thread: a look every second, and when an event wakes it, until the role
/// stops.
pub(crate) fn manager(shared: &Arc<Shared>, rx: &Receiver<SaverMsg>) {
    loop {
        match rx.recv_timeout(shared.tick) {
            Ok(SaverMsg::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(SaverMsg::Wake) | Err(RecvTimeoutError::Timeout) => shared.look(false),
        }
    }
}
