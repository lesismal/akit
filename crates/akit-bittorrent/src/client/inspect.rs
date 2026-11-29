//! What the Admin API (I157, fit's `bittorrent/inspect.go` and `api.go`) reads of a torrent
//! beyond its status, and the changes it makes besides I152–I154's: its files, its peers, its
//! trackers and web seeds, a recheck, its category, the alternative rates' state, the publish
//! entries, the event stream.
//!
//! A torrent's trackers with their announces, its peer sources and its web seeds' state, and a
//! recheck in place, are akio-bittorrent's (akio's A288). A file's bytes had are its torrent's
//! `file_progress` (akio's A320); a torrent not running gives them where its own tell them (one
//! file, every piece, or none).
//! Files' priorities are fib's 0 to 7, kept in `torrents.json` as fit keeps them and set in
//! akio-bittorrent's three (akio's A287): 0 skips a file, 1 to 4 are normal, 5 to 7 come first.

use std::sync::Arc;

use akio_bittorrent::client::Torrent;
use akio_bittorrent::magnet::Magnet;
use akio_bittorrent::metainfo::MetaInfo;
use akio_http::BodyStream;

use super::events::{Hub, Refused};
use super::publish::EntryStatus;
use super::{ApiError, ClientApi, Status, lock, state};

/// fib's normal priority, which a file has unless one is set.
pub const PRIORITY_NORMAL: u8 = 4;

/// A file of a torrent, fit's `FileStatus`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileStatus {
    /// Its index in the info dictionary's file list.
    pub index: usize,
    /// Its path in the torrent, `/` between its parts.
    pub path: String,
    /// Its size in bytes.
    pub length: u64,
    /// Its bytes had, where known: from its torrent's pieces had (akio's A320); `None` for a
    /// file of a torrent of several, part had, that does not run.
    pub completed: Option<u64>,
    /// Its priority, fib's 0 to 7: [`PRIORITY_NORMAL`] unless one is set.
    pub priority: u8,
}

/// A peer connected to a torrent, fit's `PeerStatus` but its rates and `snubbed`, which
/// akio-bittorrent does not give.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerStatus {
    /// Its address.
    pub addr: String,
    /// Its peer ID in hex.
    pub id: String,
    /// The client its extension handshake names.
    pub client: String,
    /// Dialed by us.
    pub outgoing: bool,
    /// Over uTP.
    pub utp: bool,
    /// Encrypted (MSE).
    pub encrypted: bool,
    /// It has every piece.
    pub seed: bool,
    /// Pieces it has.
    pub pieces: usize,
    /// Bytes downloaded from it.
    pub downloaded: u64,
    /// Bytes uploaded to it.
    pub uploaded: u64,
    /// We choke it.
    pub am_choking: bool,
    /// It chokes us.
    pub peer_choking: bool,
}

/// The state of a torrent's announces to a tracker under one info hash, fit's `Announces` from
/// akio-bittorrent's `TrackerState` (akio's A288). Times are seconds since 1970.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Announces {
    /// An announce is under way.
    pub updating: bool,
    /// When the last announce ended; none before the first.
    pub last_announce: Option<i64>,
    /// Its error, `""` when the tracker answered.
    pub error: String,
    /// Announces failed since the last it answered.
    pub fails: u32,
    /// When the torrent announces next; none while it does not run.
    pub next_announce: Option<i64>,
    /// The interval of its last answer, in seconds.
    pub interval: u64,
    /// Peers its last answer listed.
    pub peers: usize,
    /// The counts of its last answer; -1 when not known.
    pub seeders: i64,
    /// Leechers.
    pub leechers: i64,
}

impl Announces {
    /// A tracker not announced to (fit's `unknownAnnounces`).
    const UNKNOWN: Announces = Announces {
        updating: false,
        last_announce: None,
        error: String::new(),
        fails: 0,
        next_announce: None,
        interval: 0,
        peers: 0,
        seeders: -1,
        leechers: -1,
    };
}

/// A tracker of a torrent and the state of its announces, fit's `TrackerStatus`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackerStatus {
    /// Its URL.
    pub url: String,
    /// Its tier (BEP 12), from 0.
    pub tier: usize,
    /// The state under the torrent's v1 (or only) info hash.
    pub announces: Announces,
    /// The state under a hybrid torrent's truncated v2 hash.
    pub v2: Option<Announces>,
}

/// A source of a torrent's peers, fit's `SourceStatus`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceStatus {
    /// `tracker`, `dht`, `pex`, `lsd`, `manual` or `other`.
    pub source: &'static str,
    /// The source is used for the torrent.
    pub enabled: bool,
    /// The peers from it: those connected, as akio-bittorrent keeps no count of the addresses
    /// it was given by source (decision row 112).
    pub candidates: usize,
    /// The peers from it connected.
    pub connected: usize,
}

/// A web seed (BEP 19) of a torrent, fit's `WebSeedStatus`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebSeedStatus {
    /// Its URL.
    pub url: String,
    /// Pieces being fetched from it.
    pub active: usize,
    /// Its failures in a row.
    pub fails: u32,
    /// The last failure.
    pub error: String,
    /// When it is tried again after one, seconds since 1970.
    pub next_try: Option<i64>,
}

/// A torrent's trackers, peer sources and web seeds, fit's `Trackers`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Trackers {
    /// Its trackers, by tier.
    pub trackers: Vec<TrackerStatus>,
    /// Its peers' sources, while it runs.
    pub sources: Vec<SourceStatus>,
    /// Its web seeds (http and https).
    pub web_seeds: Vec<WebSeedStatus>,
}

/// Seconds since 1970 of `at`, an `Instant` of this process.
fn wall(at: std::time::Instant) -> i64 {
    let now = std::time::Instant::now();
    let sys = std::time::SystemTime::now();
    let t = if at <= now {
        sys.checked_sub(now.duration_since(at))
    } else {
        sys.checked_add(at.duration_since(now))
    };
    t.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

fn announces_of(s: &akio_bittorrent::client::TrackerState, running: bool) -> Announces {
    let count = |v: Option<u32>| v.map_or(-1, i64::from);
    Announces {
        updating: s.updating,
        last_announce: s.last.map(wall),
        error: s.last_error.clone().unwrap_or_default(),
        fails: s.fails,
        next_announce: running.then(|| wall(s.next)),
        interval: s.interval.as_secs(),
        peers: s.peers,
        seeders: count(s.seeders),
        leechers: count(s.leechers),
    }
}

/// What `t` reports of its trackers, sources and web seeds (akio's A288), the trackers in the
/// tiers `listed` gives them; `cfg` says which sources are on.
fn reported(
    t: &Torrent,
    listed: &[(String, usize)],
    cfg: &akit_config::bittorrent::BitTorrentClient,
) -> Trackers {
    use akio_bittorrent::client::{PeerSource, TorrentStatus};
    let running = !matches!(t.stats().status, TorrentStatus::Paused);
    let v1 = t.info_hash();
    let mut out = Trackers::default();
    for s in t.trackers() {
        let a = announces_of(&s, running);
        if let Some(tr) = out.trackers.iter_mut().find(|x| x.url == s.url) {
            if s.info_hash == v1 {
                tr.v2 = Some(std::mem::replace(&mut tr.announces, a));
            } else {
                tr.v2 = Some(a);
            }
            continue;
        }
        let tier = listed
            .iter()
            .find(|(u, _)| *u == s.url)
            .map_or(listed.len(), |(_, t)| *t);
        out.trackers.push(TrackerStatus {
            url: s.url,
            tier,
            announces: a,
            v2: None,
        });
    }
    out.trackers.sort_by_key(|t| t.tier);
    let private = t.info().is_some_and(|i| i.private);
    let peers = t.peers();
    let mut by = |name: &'static str, enabled: bool, of: &dyn Fn(PeerSource) -> bool| {
        let n = peers.iter().filter(|p| of(p.source)).count();
        out.sources.push(SourceStatus {
            source: name,
            enabled,
            candidates: n,
            connected: n,
        });
    };
    by(
        "tracker",
        !listed.is_empty() || !out.trackers.is_empty(),
        &|s| s == PeerSource::Tracker,
    );
    by("dht", cfg.dht_on() && !private, &|s| s == PeerSource::Dht);
    by("pex", cfg.pex_on() && !private, &|s| s == PeerSource::Pex);
    by("lsd", cfg.lsd && !private, &|s| s == PeerSource::Lsd);
    by("manual", true, &|s| s == PeerSource::Manual);
    by("other", true, &|s| {
        !matches!(
            s,
            PeerSource::Tracker
                | PeerSource::Dht
                | PeerSource::Pex
                | PeerSource::Lsd
                | PeerSource::Manual
        )
    });
    for w in t.web_seeds() {
        if !(w.url.starts_with("http://") || w.url.starts_with("https://")) {
            continue;
        }
        out.web_seeds.push(WebSeedStatus {
            active: usize::from(w.piece.is_some()),
            fails: w.fails,
            error: w.last_error.unwrap_or_default(),
            next_try: w
                .retry_in
                .filter(|d| !d.is_zero())
                .and_then(|d| std::time::Instant::now().checked_add(d))
                .map(wall),
            url: w.url,
        });
    }
    out
}

/// The alternative rates, fit's `AltSpeedStatus`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AltSpeedStatus {
    /// `auto`, `on` or `off`.
    pub mode: String,
    /// The config has `alt_speed`: without it the alternative rates never hold.
    pub configured: bool,
    /// They hold now.
    pub active: bool,
    /// The alternative rates, bytes a second; 0 unlimited.
    pub upload_rate: u64,
    /// Download.
    pub download_rate: u64,
}

/// The trackers, by tier, and the web seeds `mi` and `magnet` name, fit's `listed`.
fn listed(mi: Option<&MetaInfo>, magnet: &str) -> (Vec<(String, usize)>, Vec<String>) {
    let mut trackers: Vec<(String, usize)> = Vec::new();
    let mut seeds = Vec::new();
    if let Some(mi) = mi {
        let tiers: Vec<Vec<String>> = if mi.announce_list.is_empty() {
            mi.announce.iter().map(|a| vec![a.clone()]).collect()
        } else {
            mi.announce_list.clone()
        };
        for (tier, urls) in tiers.into_iter().enumerate() {
            for url in urls {
                trackers.push((url, tier));
            }
        }
        seeds.extend(mi.url_list.iter().cloned());
    }
    if !magnet.is_empty() {
        if let Ok(m) = Magnet::parse(magnet) {
            for u in m.trackers {
                if !trackers.iter().any(|(t, _)| *t == u) {
                    let tier = trackers.len();
                    trackers.push((u, tier));
                }
            }
            for u in m.web_seeds {
                if !seeds.contains(&u) {
                    seeds.push(u);
                }
            }
        }
    }
    seeds.retain(|u| u.starts_with("http://") || u.starts_with("https://"));
    (trackers, seeds)
}

/// The files of `r`'s info dictionary, once known.
fn info_files(r: &super::Rec) -> Result<usize, ApiError> {
    r.mi.as_ref()
        .map(|m| m.info.files.len())
        .or_else(|| {
            r.torrent
                .as_ref()
                .and_then(Torrent::info)
                .map(|i| i.files.len())
        })
        .ok_or_else(|| ApiError::BadRequest("its info is not known yet".into()))
}

/// Sets `r`'s priorities, in its entry and its torrent (A287). It may want pieces it lacks now:
/// its next completion counts, as fit's.
fn set_priorities(r: &mut super::Rec, p: &[i64]) {
    r.entry.set_priorities(p);
    r.entry.completed = false;
    if let Some(t) = &r.torrent {
        let p: Vec<_> = p.iter().copied().map(super::file_priority).collect();
        t.set_file_priorities(&p);
    }
}

impl ClientApi {
    /// Whether the client runs.
    #[must_use]
    pub fn running(&self) -> bool {
        lock(&self.0.run).is_some()
    }

    /// Torrent `id`'s files, padding left out.
    ///
    /// # Errors
    ///
    /// Not running, no such torrent.
    pub fn files(&self, id: &str) -> Result<Vec<FileStatus>, ApiError> {
        self.with(|run| {
            let i = run.find(id).ok_or(ApiError::NotFound)?;
            let r = run.recs.get(i).ok_or(ApiError::NotFound)?;
            let st = run.status(r);
            let Some(mi) =
                r.mi.clone()
                    .or_else(|| r.torrent.as_ref().and_then(Torrent::metainfo))
            else {
                return Ok(Vec::new());
            };
            let wanted: Vec<_> = mi
                .info
                .files
                .iter()
                .enumerate()
                .filter(|(_, f)| !f.padding)
                .collect();
            let one = wanted.len() == 1;
            let prios = r.entry.priorities();
            let progress = r
                .torrent
                .as_ref()
                .map(Torrent::file_progress)
                .filter(|p| p.len() == mi.info.files.len());
            Ok(wanted
                .into_iter()
                .map(|(index, f)| FileStatus {
                    index,
                    path: if f.path.is_empty() {
                        mi.info.name.clone()
                    } else {
                        f.path.join("/")
                    },
                    length: f.length,
                    completed: if let Some(p) = &progress {
                        p.get(index).copied()
                    } else if st.complete {
                        Some(f.length)
                    } else if st.pieces_have == 0 {
                        Some(0)
                    } else if one {
                        Some(st.completed.min(f.length))
                    } else {
                        None
                    },
                    priority: prios
                        .get(index)
                        .and_then(|p| u8::try_from(*p).ok())
                        .unwrap_or(PRIORITY_NORMAL),
                })
                .collect())
        })
    }

    /// The peers connected to torrent `id`, in the order akio-bittorrent gives them; none while
    /// it does not run.
    ///
    /// # Errors
    ///
    /// Not running, no such torrent.
    pub fn peers(&self, id: &str) -> Result<Vec<PeerStatus>, ApiError> {
        let t = self.with(|run| {
            let i = run.find(id).ok_or(ApiError::NotFound)?;
            Ok(run.recs.get(i).and_then(|r| r.torrent.clone()))
        })?;
        let Some(t) = t else {
            return Ok(Vec::new());
        };
        let total = t.stats().pieces_total;
        Ok(t.peers()
            .into_iter()
            .map(|p| PeerStatus {
                addr: p.addr.to_string(),
                id: super::hex(&p.id),
                client: p.client.unwrap_or_default(),
                outgoing: p.outgoing,
                utp: p.utp,
                encrypted: p.encrypted,
                seed: total > 0 && p.pieces >= total,
                pieces: p.pieces,
                downloaded: p.downloaded,
                uploaded: p.uploaded,
                am_choking: p.am_choking,
                peer_choking: p.peer_choking,
            })
            .collect())
    }

    /// Sets the priority of torrent `id`'s file `index` (its index in the info dictionary's file
    /// list), fib's 0 to 7, once its info is known, as fit's `SetFilePriority`; saved at once.
    ///
    /// # Errors
    ///
    /// Not running, no such torrent, its info not known, a bad index or priority, the state not
    /// written.
    pub fn set_file_priority(&self, id: &str, index: i64, priority: i64) -> Result<(), ApiError> {
        self.with(|run| {
            let i = run.find(id).ok_or(ApiError::NotFound)?;
            let r = run.recs.get_mut(i).ok_or(ApiError::NotFound)?;
            let n = info_files(r)?;
            super::check_priorities(&[priority], None)?;
            let at = usize::try_from(index)
                .ok()
                .filter(|x| *x < n)
                .ok_or_else(|| ApiError::BadRequest(format!("file {index} of {n}")))?;
            let mut p = r.entry.priorities();
            p.resize(n, i64::from(PRIORITY_NORMAL));
            if let Some(slot) = p.get_mut(at) {
                *slot = priority;
            }
            set_priorities(r, &p);
            run.save().map_err(ApiError::Io)
        })
    }

    /// Sets the priorities of every file of torrent `id`, one a file, once its info is known,
    /// as fit's `SetFilePriorities` (`bt_stream` downloads only the files it streams); saved
    /// at once.
    ///
    /// # Errors
    ///
    /// As [`set_file_priority`](Self::set_file_priority), and as many priorities as files.
    pub fn set_file_priorities(&self, id: &str, priorities: &[i64]) -> Result<(), ApiError> {
        self.with(|run| {
            let i = run.find(id).ok_or(ApiError::NotFound)?;
            let r = run.recs.get_mut(i).ok_or(ApiError::NotFound)?;
            let n = info_files(r)?;
            if priorities.len() != n {
                return Err(ApiError::BadRequest(format!(
                    "{} priorities for {n} files",
                    priorities.len()
                )));
            }
            super::check_priorities(priorities, Some(n))?;
            set_priorities(r, priorities);
            run.save().map_err(ApiError::Io)
        })
    }

    /// Torrent `id`'s trackers with the state of their announces, in tier order, the sources
    /// of its peers and its web seeds with theirs (akio's A288), fit's `Trackers`. While the
    /// torrent is not in the client (a broken one) the trackers and web seeds its .torrent file
    /// or magnet link names are listed, their state unknown, and no sources.
    ///
    /// # Errors
    ///
    /// Not running, no such torrent.
    pub fn trackers(&self, id: &str) -> Result<Trackers, ApiError> {
        self.with(|run| {
            let i = run.find(id).ok_or(ApiError::NotFound)?;
            let r = run.recs.get(i).ok_or(ApiError::NotFound)?;
            let mi =
                r.mi.clone()
                    .or_else(|| r.torrent.as_ref().and_then(Torrent::metainfo));
            let (trackers, seeds) = listed(mi.as_ref(), &r.entry.magnet);
            if let Some(t) = &r.torrent {
                return Ok(reported(t, &trackers, &run.cfg));
            }
            Ok(Trackers {
                trackers: trackers
                    .into_iter()
                    .map(|(url, tier)| TrackerStatus {
                        url,
                        tier,
                        announces: Announces::UNKNOWN,
                        v2: None,
                    })
                    .collect(),
                sources: Vec::new(),
                web_seeds: seeds
                    .into_iter()
                    .map(|url| WebSeedStatus {
                        url,
                        active: 0,
                        fails: 0,
                        error: String::new(),
                        next_try: None,
                    })
                    .collect(),
            })
        })
    }

    /// Checks torrent `id`'s data again, every piece, in place (akio's A288,
    /// `Torrent::recheck`, fit's `Recheck`): it keeps its place, priorities, limits, pause and
    /// counters, its peers dropped and dialed again after; its resume data is removed, so that
    /// a restart in the middle checks it all again. A magnet link whose info has not come has
    /// nothing to check.
    ///
    /// # Errors
    ///
    /// Not running, no such torrent, its info not known, a check running already
    /// ([`ApiError::CannotCheck`]).
    pub fn recheck(&self, id: &str) -> Result<Status, ApiError> {
        self.with(|run| {
            let i = run.find(id).ok_or(ApiError::NotFound)?;
            let r = run.recs.get_mut(i).ok_or(ApiError::NotFound)?;
            let Some(t) = r.torrent.clone() else {
                return Err(ApiError::CannotCheck);
            };
            if t.info().is_none() {
                return Err(ApiError::BadRequest(
                    "its info is not known yet: nothing to check".into(),
                ));
            }
            if !t.recheck() {
                return Err(ApiError::CannotCheck);
            }
            r.err.clear();
            let _ = std::fs::remove_file(state::resume_path(&run.data_dir, &r.entry.id));
            run.recs
                .get(i)
                .map(|r| run.status(r))
                .ok_or(ApiError::NotFound)
        })
    }

    /// Puts torrent `id` in category `name` (`""` for none): its limits follow it; its files
    /// stay where they are, as fit's.
    ///
    /// # Errors
    ///
    /// Not running, no such torrent or category, the state not written.
    pub fn set_category(&self, id: &str, name: &str) -> Result<Status, ApiError> {
        self.with(|run| {
            if !name.is_empty() && run.cfg.category(name).is_none() {
                return Err(ApiError::BadRequest(format!(
                    "no category is named {name:?}"
                )));
            }
            let i = run.find(id).ok_or(ApiError::NotFound)?;
            if let Some(r) = run.recs.get_mut(i) {
                name.clone_into(&mut r.entry.category);
            }
            run.apply_limits();
            run.save().map_err(ApiError::Io)?;
            run.recs
                .get(i)
                .map(|r| run.status(r))
                .ok_or(ApiError::NotFound)
        })
    }

    /// The alternative rates: the API's choice, whether the config has them, whether they hold.
    ///
    /// # Errors
    ///
    /// Not running.
    pub fn alt_speed_status(&self) -> Result<AltSpeedStatus, ApiError> {
        let (mode, active) = self.alt_speed()?;
        self.with(|run| {
            let a = run.cfg.alt_speed.as_ref();
            Ok(AltSpeedStatus {
                mode: mode.clone(),
                configured: a.is_some(),
                active,
                upload_rate: a.map_or(0, |a| a.upload_rate),
                download_rate: a.map_or(0, |a| a.download_rate),
            })
        })
    }

    /// The publish entries' states (I156).
    #[must_use]
    pub fn publishing(&self) -> Vec<EntryStatus> {
        lock(&self.0.pubs).iter().map(|s| lock(s).clone()).collect()
    }

    /// Subscribes the stream `start` begins to the role's events after `after` (0 for none):
    /// see [`super::events`].
    ///
    /// # Errors
    ///
    /// Not running, [`ApiError::TooManySubscribers`], or the connection gone
    /// ([`ApiError::Io`]).
    pub fn subscribe(
        &self,
        after: u64,
        start: impl FnOnce() -> Option<BodyStream>,
    ) -> Result<(), ApiError> {
        // The hub's own lock, not the role's, which an API call writing the state may hold:
        // this is called on the Admin API's I/O thread.
        self.hub().subscribe(after, start).map_err(|e| match e {
            Refused::Closed => ApiError::NotRunning,
            Refused::Full => ApiError::TooManySubscribers,
            Refused::Gone => ApiError::Io("the connection went away".into()),
        })
    }

    /// Whether the role's events are still published: until the role stops.
    #[must_use]
    pub fn events_open(&self) -> bool {
        self.0.events.open()
    }

    pub(crate) fn hub(&self) -> Arc<Hub> {
        Arc::clone(&self.0.events)
    }
}
