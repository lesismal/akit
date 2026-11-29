//! The torrents `bt_stream` adds on the fly (I155, fit's `AddTemporary`, `RemoveTemporary`,
//! `TemporaryBytes` and its handler's `temps.go`): added from a magnet link, marked temporary in
//! `torrents.json`, bounded in number by the caller, never queued, and removed with their data
//! once no stream has read them for their linger (`temporary_ttl`), and when a state is read at
//! start.
//!
//! The streams of each torrent are counted here, in the role's state, rather than in the
//! handler's: the manager's look, which runs every second on the role's own thread, removes a
//! temporary torrent no stream holds once its linger passed, under the role's lock, so that a
//! stream either holds it before the look (and the look leaves it) or finds it gone after (and
//! adds it again). Nothing waits for a removal, and no timer of its own is armed.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use akio_bittorrent::client::{FilePriority, Torrent};

use super::{AddRequest, ApiError, ClientApi, Run, Source, Status, lock};

/// A torrent `bt_stream` reads: its streams, and when it may go once none does.
#[derive(Debug, Clone)]
pub(crate) struct Streamed {
    id: String,
    streams: usize,
    /// When a temporary torrent no stream reads is removed.
    until: Option<Instant>,
}

/// A torrent's hold by a stream ([`ClientApi::hold`]), given back with its linger when dropped.
#[derive(Debug)]
pub struct Hold {
    api: ClientApi,
    id: String,
    ttl: Duration,
}

impl Drop for Hold {
    fn drop(&mut self) {
        let mut g = lock(&self.api.0.streams);
        if let Some(s) = g.iter_mut().find(|s| s.id == self.id) {
            s.streams = s.streams.saturating_sub(1);
            if s.streams == 0 {
                s.until = Instant::now().checked_add(self.ttl);
            }
        }
    }
}

impl Run {
    /// Removes the temporary torrents no stream has read for their linger; the entries of
    /// torrents gone or no longer read dropped. Whether the list changed.
    pub(crate) fn remove_lingered(
        &mut self,
        streams: &Mutex<Vec<Streamed>>,
        meters: &Mutex<super::metrics::Meters>,
    ) -> bool {
        let now = Instant::now();
        let mut gone = Vec::new();
        {
            let mut g = lock(streams);
            g.retain(|s| {
                let Some(i) = self.find(&s.id) else {
                    return false;
                };
                let temp = self.recs.get(i).is_some_and(|r| r.entry.temporary());
                if s.streams > 0 {
                    return true;
                }
                if !temp {
                    return false;
                }
                if s.until.is_some_and(|u| u <= now) {
                    gone.push(s.id.clone());
                    return false;
                }
                true
            });
        }
        let mut changed = false;
        for id in gone {
            if let Some(i) = self.find(&id) {
                changed |= self.remove_at(i, true, meters).is_ok();
            }
        }
        changed
    }

    /// Removes the temporary torrents a state read at start lists, with their data (fit's).
    pub(crate) fn remove_temporaries_left(&mut self, meters: &Mutex<super::metrics::Meters>) {
        while let Some(i) = self.recs.iter().position(|r| r.entry.temporary()) {
            if self.remove_at(i, true, meters).is_err() {
                break;
            }
        }
    }

    /// The bytes the temporary torrents whose info is known want: what they take on the disk
    /// once downloaded.
    fn temporary_bytes(&self) -> u64 {
        self.recs
            .iter()
            .filter(|r| r.entry.temporary())
            .filter_map(|r| {
                let t = r.torrent.as_ref()?;
                let info = t.info()?;
                let prios = t.file_priorities();
                Some(
                    info.files
                        .iter()
                        .enumerate()
                        .filter(|(i, f)| !f.padding && prios.get(*i) != Some(&FilePriority::Skip))
                        .map(|(_, f)| f.length)
                        .fold(0u64, u64::saturating_add),
                )
            })
            .fold(0u64, u64::saturating_add)
    }
}

impl ClientApi {
    /// Adds a torrent as [`add`](Self::add) does, marked temporary, unless `limit` temporary
    /// torrents are held already ([`ApiError::TooManyTemporary`]), as fit's `AddTemporary`.
    ///
    /// # Errors
    ///
    /// As [`add`](Self::add), and [`ApiError::TooManyTemporary`].
    pub fn add_temporary(
        &self,
        src: Source,
        req: AddRequest,
        limit: usize,
    ) -> Result<Status, ApiError> {
        self.with(|run| run.add(src, req, limit.max(1)))
    }

    /// Removes torrent `id` with its data when it is temporary; whether it did.
    ///
    /// # Errors
    ///
    /// Not running, the state not written.
    pub fn remove_temporary(&self, id: &str) -> Result<bool, ApiError> {
        let meters = &self.0.meters;
        self.with(|run| {
            let Some(i) = run.find(id) else {
                return Ok(false);
            };
            if !run.recs.get(i).is_some_and(|r| r.entry.temporary()) {
                return Ok(false);
            }
            run.remove_at(i, true, meters).map(|()| true)
        })
    }

    /// Marks torrent `id` temporary, or keeps it as any other; saved at once.
    ///
    /// # Errors
    ///
    /// Not running, no such torrent, the state not written.
    pub fn set_temporary(&self, id: &str, on: bool) -> Result<(), ApiError> {
        self.with(|run| {
            let i = run.find(id).ok_or(ApiError::NotFound)?;
            let r = run.recs.get_mut(i).ok_or(ApiError::NotFound)?;
            if r.entry.temporary() == on {
                return Ok(());
            }
            r.entry.set_temporary(on);
            run.save().map_err(ApiError::Io)
        })
    }

    /// The bytes the temporary torrents want, those whose info is known.
    ///
    /// # Errors
    ///
    /// Not running.
    pub fn temporary_bytes(&self) -> Result<u64, ApiError> {
        self.with(|run| Ok(run.temporary_bytes()))
    }

    /// Whether torrent `id` is temporary.
    ///
    /// # Errors
    ///
    /// Not running, no such torrent.
    pub fn is_temporary(&self, id: &str) -> Result<bool, ApiError> {
        self.with(|run| {
            let i = run.find(id).ok_or(ApiError::NotFound)?;
            Ok(run.recs.get(i).is_some_and(|r| r.entry.temporary()))
        })
    }

    /// Torrent `id` in akio-bittorrent's client, for a stream to read; `None` while it does
    /// not run there (a broken one).
    ///
    /// # Errors
    ///
    /// Not running, no such torrent.
    pub fn torrent(&self, id: &str) -> Result<Option<Torrent>, ApiError> {
        self.with(|run| {
            let i = run.find(id).ok_or(ApiError::NotFound)?;
            Ok(run.recs.get(i).and_then(|r| r.torrent.clone()))
        })
    }

    /// Holds torrent `id` for a stream: while held it is not removed for its linger; once the
    /// last hold is dropped, a temporary one goes `ttl` later. `None` when the role does not
    /// hold it (removed meanwhile: look it up, or add it, again).
    #[must_use]
    pub fn hold(&self, id: &str, ttl: Duration) -> Option<Hold> {
        let g = lock(&self.0.run);
        let run = g.as_ref()?;
        run.find(id)?;
        let mut s = lock(&self.0.streams);
        match s.iter_mut().find(|x| x.id == id) {
            Some(x) => {
                x.streams = x.streams.saturating_add(1);
                x.until = None;
            }
            None => s.push(Streamed {
                id: id.to_owned(),
                streams: 1,
                until: None,
            }),
        }
        Some(Hold {
            api: self.clone(),
            id: id.to_owned(),
            ttl,
        })
    }

    /// How many streams hold torrent `id` (for tests and the handler's statistics).
    #[must_use]
    pub fn streams_of(&self, id: &str) -> usize {
        lock(&self.0.streams)
            .iter()
            .find(|s| s.id == id)
            .map_or(0, |s| s.streams)
    }
}
