//! The tracker's shared `store` (I159, fit's `bittorrent/tracker/sharedstore`, its I207): the
//! swarms the trackers of several instances share, so that they answer as one.
//!
//! The tracker serves each announce and scrape on the I/O thread that read it, and so may not
//! wait for the network (rule 1). This store never does: each instance keeps its own peers in its
//! `TrackerServer`, answering from it at once as without a shared store, and a thread of the
//! store's own makes every round trip, each within `request_timeout`:
//!
//! - each announce is queued (bounded by `queue`, one entry a peer and torrent, a later announce
//!   taking an earlier one's place) and written to the shared storage in pipelined batches, as
//!   soon as the round trip before ends;
//! - for each torrent announced or scraped here, the store reads a random sample of the shared
//!   swarm's seeders and leechers, and its counts, every `refresh`, and keeps it (bounded:
//!   `cache_torrents` torrents of `cache_peers` peers of each kind);
//! - an announce is answered with peers of that sample first, then the instance's own, a seeder
//!   getting leechers only, and with the larger of each count, the instance's own or the shared
//!   one; a scrape alike.
//!
//! So an instance learns of another's peers within a refresh, and a torrent it has not served
//! yet is answered from its own peers until its sample is read. While the shared storage cannot
//! be reached the store goes on from memory: announces are answered with the instance's own
//! peers and the samples younger than three refreshes, and queued for when it is back (past the
//! queue, dropped and counted).
//!
//! What a request does here: a short lock of one of the queue's sixteen shards and one of the
//! cache's, never a lock the store's thread holds across a round trip.

mod redis;

pub(crate) use redis::open as open_redis;

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr, SocketAddrV4, SocketAddrV6};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::{Duration, Instant};

use akio_bittorrent::tracker::{AnnounceResponse, Event, TrackerServer};

/// An info hash, or a peer ID.
pub(crate) type Id = [u8; 20];

/// How the store batches its round trips (fit's).
/// Announces written in one round trip, and such round trips before the samples are looked at.
pub(crate) const WRITE_BATCH: usize = 512;
pub(crate) const WRITE_ROUNDS: usize = 8;
/// Samples read in one round trip, and such round trips in a cycle.
const FETCH_BATCH: usize = 256;
const FETCH_ROUNDS: usize = 16;
/// Torrents whose peers have all expired removed from the shared storage in a round trip, and
/// such round trips at most every sweep.
const SWEEP_BATCH: usize = 256;
const SWEEP_ROUNDS: usize = 16;
/// How many refreshes a sample is used for.
const STALE_REFRESHES: u32 = 3;
/// How long a listing of the shared storage's torrents may take.
const RANGE_TIMEOUT: Duration = Duration::from_secs(60);
/// fit's `sweepEvery`: how often expired torrents are swept.
pub(crate) const SWEEP_EVERY: Duration = Duration::from_secs(60);
/// The shards of the queue and of the cache.
const SHARDS: usize = 16;

/// The bounds a write is made under: the tracker's, for all instances together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Bounds {
    pub(crate) torrents: usize,
    pub(crate) per_torrent: usize,
    pub(crate) peers: usize,
    pub(crate) ttl: Duration,
}

/// The store's settings: `store`'s, with the tracker's bounds.
#[derive(Debug, Clone)]
pub(crate) struct Config {
    pub(crate) bounds: Bounds,
    pub(crate) refresh: Duration,
    pub(crate) timeout: Duration,
    pub(crate) queue: usize,
    pub(crate) cache_torrents: usize,
    pub(crate) cache_peers: usize,
    /// How often expired torrents are swept: [`SWEEP_EVERY`], shorter in tests.
    pub(crate) sweep_every: Duration,
}

impl Config {
    /// The settings of `store` and `tracker`, their defaults filled in.
    pub(crate) fn of(
        store: &akit_config::bittorrent::BitTorrentTrackerStore,
        tracker: &akit_config::bittorrent::BitTorrentTracker,
    ) -> Config {
        Config {
            bounds: bounds_of(tracker),
            refresh: store.refresh_or(),
            timeout: store.timeout(),
            queue: store.queue_or(),
            cache_torrents: store.torrents(),
            cache_peers: store.peers(),
            sweep_every: SWEEP_EVERY,
        }
    }
}

/// The tracker's bounds of `cfg`.
pub(crate) fn bounds_of(cfg: &akit_config::bittorrent::BitTorrentTracker) -> Bounds {
    Bounds {
        torrents: cfg.torrents(),
        per_torrent: cfg.peers_per_torrent(),
        peers: cfg.peers(),
        ttl: cfg.ttl(),
    }
}

/// A torrent's counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) complete: u32,
    pub(crate) incomplete: u32,
    pub(crate) downloaded: u32,
}

impl Counts {
    fn max(self, o: Counts) -> Counts {
        Counts {
            complete: self.complete.max(o.complete),
            incomplete: self.incomplete.max(o.incomplete),
            downloaded: self.downloaded.max(o.downloaded),
        }
    }

    fn any(self) -> bool {
        self.complete > 0 || self.incomplete > 0
    }
}

/// An announce waiting to be written to the shared storage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Write {
    pub(crate) h: Id,
    pub(crate) id: Id,
    pub(crate) v4: Option<SocketAddrV4>,
    pub(crate) v6: Option<SocketAddrV6>,
    pub(crate) seeder: bool,
    /// One of the announces it stands for completed the download.
    pub(crate) completed: bool,
    /// The latest stopped.
    pub(crate) stopped: bool,
    /// When its latest announce came.
    pub(crate) at: Instant,
}

/// What the shared storage made of a write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Ok,
    /// One torrent more than `max_torrents`.
    Full,
    /// A peer more than `max_peers_per_torrent`.
    SwarmFull,
    /// One more than `max_peers` in all.
    PeersFull,
    /// The storage answered the write with an error.
    Failed,
}

/// A peer of a sample.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemotePeer {
    pub(crate) id: Id,
    pub(crate) v4: Option<SocketAddrV4>,
    pub(crate) v6: Option<SocketAddrV6>,
    /// On this instance's clock.
    pub(crate) expires: Instant,
}

/// A sample of a torrent's shared swarm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub(crate) at: Instant,
    pub(crate) counts: Counts,
    /// Leechers, seeders.
    pub(crate) lists: [Vec<RemotePeer>; 2],
}

/// The shared storage of one kind. `write`, `fetch`, `totals` and `sweep` are called by the
/// store's thread alone; `scan` by any thread, at the same time as those. Each round trip ends
/// by `deadline`.
pub(crate) trait Backend: Send + Sync {
    fn kind(&self) -> &'static str;
    /// Writes `ws`, made under `b`, `now` being the time on this instance's clock (a write's
    /// age is `now` less its `at`).
    fn write(
        &self,
        ws: &[Write],
        b: &Bounds,
        now: Instant,
        deadline: Instant,
    ) -> Result<Vec<Outcome>, String>;
    /// Reads a sample of each of `hs`, `peers` of each kind at most, `now` being when it is
    /// asked; `None` for one that cannot be read.
    fn fetch(
        &self,
        hs: &[Id],
        peers: usize,
        now: Instant,
        deadline: Instant,
    ) -> Result<Vec<Option<Snapshot>>, String>;
    /// The torrents and peers kept.
    fn totals(&self, deadline: Instant) -> Result<(usize, usize), String>;
    /// Removes up to `max` torrents whose peers have all expired; how many it looked at.
    fn sweep(&self, max: usize, deadline: Instant) -> Result<usize, String>;
    /// Calls `f` with each torrent kept that has peers, and its counts, until `f` returns false;
    /// each round trip within `timeout`, all of them by `deadline`.
    fn scan(
        &self,
        deadline: Instant,
        timeout: Duration,
        f: &mut dyn FnMut(Id, Counts) -> bool,
    ) -> Result<(), String>;
    fn close(&self);
}

/// How the store is doing, for the tracker's statistics (fit's `sharedstore.Status`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    /// The shared storage's kind: `redis`.
    pub kind: &'static str,
    /// The last round trip to it succeeded.
    pub reachable: bool,
    /// The last one's error while it does not.
    pub error: String,
    /// What the shared storage keeps, of every instance, as last read (every refresh).
    pub torrents: usize,
    /// The peers it keeps.
    pub peers: usize,
    /// What this instance keeps in memory.
    pub local_torrents: usize,
    /// Its peers.
    pub local_peers: usize,
    /// Announces waiting to be written.
    pub queued: usize,
    /// Torrents with a sample.
    pub cached: usize,
    /// Announces written.
    pub written: u64,
    /// Announces dropped past the queue, or expired while waiting.
    pub dropped: u64,
    /// Announces the shared storage's bounds refused (answered, but not shared).
    pub refused: u64,
    /// Announces it answered with an error.
    pub failed: u64,
}

/// An announce as the store takes it.
#[derive(Debug, Clone)]
pub(crate) struct Announce {
    pub(crate) h: Id,
    pub(crate) id: Id,
    /// The peer's address: its source and the port it announced.
    pub(crate) addr: SocketAddr,
    pub(crate) seeder: bool,
    pub(crate) event: Event,
    /// The peers it gets at most.
    pub(crate) want: usize,
    /// The families it gets peers of.
    pub(crate) want_v4: bool,
    pub(crate) want_v6: bool,
}

type PKey = (Id, Id);

#[derive(Default)]
struct QShard {
    pending: HashMap<PKey, Write>,
    order: VecDeque<PKey>,
}

/// A torrent this instance serves, with its sample.
#[derive(Default)]
struct Entry {
    /// Its last announce or scrape here, in nanoseconds since the store's base.
    used: AtomicU64,
    snap: RwLock<Option<Arc<Snapshot>>>,
}

impl Entry {
    fn snap(&self) -> Option<Arc<Snapshot>> {
        self.snap
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Inner {
    cfg: Config,
    /// The backend, taken by the store's thread when it stops, so that it is closed there.
    backend: Mutex<Option<Arc<dyn Backend>>>,
    kind: &'static str,
    stale: Duration,
    base: Instant,
    bounds: RwLock<Bounds>,

    queue: [Mutex<QShard>; SHARDS],
    queued: AtomicUsize,
    /// Where the next take starts.
    turn: AtomicUsize,

    cache: [RwLock<HashMap<Id, Arc<Entry>>>; SHARDS],
    entries: AtomicUsize,

    /// The thread is to look at the queue and the cache: set by requests, which take `wake`'s
    /// lock only when they set it, so that a busy tracker's requests seldom take it.
    woken: AtomicBool,
    wake: Mutex<()>,
    cv: Condvar,
    stop: AtomicBool,

    reachable: AtomicBool,
    last_err: Mutex<Option<String>>,
    /// The totals have been read.
    read: AtomicBool,
    torrents: AtomicUsize,
    peers: AtomicUsize,
    written: AtomicU64,
    dropped: AtomicU64,
    refused: AtomicU64,
    failed: AtomicU64,

    /// The thread's turns, for tests to wait on.
    #[cfg(test)]
    turns: Mutex<u64>,
    #[cfg(test)]
    turned: Condvar,
}

/// A tracker store shared through a [`Backend`], with its thread. Its methods may be called from
/// any thread; `announce` and `scrape` take short locks only. Dropping it stops its thread.
pub(crate) struct SharedStore {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for SharedStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedStore")
            .field("kind", &self.inner.kind)
            .finish_non_exhaustive()
    }
}

impl Drop for SharedStore {
    fn drop(&mut self) {
        self.close();
    }
}

/// The shard `i` of `a`, modulo their number.
fn shard<T>(a: &[T; SHARDS], i: usize) -> &T {
    let [first, ..] = a;
    a.get(i.checked_rem(SHARDS).unwrap_or(0)).unwrap_or(first)
}

fn nanos(d: Duration) -> u64 {
    u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)
}

impl Inner {
    fn new(b: Arc<dyn Backend>, cfg: Config) -> Inner {
        Inner {
            stale: cfg.refresh.saturating_mul(STALE_REFRESHES),
            bounds: RwLock::new(cfg.bounds),
            kind: b.kind(),
            backend: Mutex::new(Some(b)),
            cfg,
            base: Instant::now(),
            queue: Default::default(),
            queued: AtomicUsize::new(0),
            turn: AtomicUsize::new(0),
            cache: Default::default(),
            entries: AtomicUsize::new(0),
            woken: AtomicBool::new(false),
            wake: Mutex::new(()),
            cv: Condvar::new(),
            stop: AtomicBool::new(false),
            reachable: AtomicBool::new(false),
            last_err: Mutex::new(None),
            read: AtomicBool::new(false),
            torrents: AtomicUsize::new(0),
            peers: AtomicUsize::new(0),
            written: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            refused: AtomicU64::new(0),
            failed: AtomicU64::new(0),
            #[cfg(test)]
            turns: Mutex::new(0),
            #[cfg(test)]
            turned: Condvar::new(),
        }
    }

    /// Tells the tests waiting for a turn of the thread that one ended.
    fn turn_done(&self) {
        #[cfg(test)]
        {
            let mut t = lock(&self.turns);
            *t = t.wrapping_add(1);
            drop(t);
            self.turned.notify_all();
        }
    }

    fn bounds(&self) -> Bounds {
        *self.bounds.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn since(&self, t: Instant) -> u64 {
        nanos(t.saturating_duration_since(self.base))
    }

    /// Wakes the store's thread.
    fn signal(&self) {
        if !self.woken.swap(true, Ordering::AcqRel) {
            // Taken after the flag is set: the thread either saw it, or waits and is notified.
            let _g = lock(&self.wake);
            self.cv.notify_one();
        }
    }

    fn qshard(&self, h: &Id) -> &Mutex<QShard> {
        shard(&self.queue, usize::from(h[2]))
    }

    fn cshard(&self, h: &Id) -> &RwLock<HashMap<Id, Arc<Entry>>> {
        shard(&self.cache, usize::from(h[1]))
    }

    /// Queues `a` for the shared storage.
    fn enqueue(&self, a: &Announce, now: Instant) {
        let stopped = a.event == Event::Stopped;
        if !stopped && a.addr.port() == 0 {
            return; // a peer that wants peers but is not to be handed out
        }
        let (v4, v6) = match a.addr {
            SocketAddr::V4(v) => (Some(v), None),
            SocketAddr::V6(v) => (None, Some(v)),
        };
        let k = (a.h, a.id);
        let mut q = lock(self.qshard(&a.h));
        if let Some(w) = q.pending.get_mut(&k) {
            if v4.is_some() {
                w.v4 = v4;
            }
            if v6.is_some() {
                w.v6 = v6;
            }
            w.seeder = a.seeder;
            w.completed = !stopped && (w.completed || a.event == Event::Completed);
            w.stopped = stopped;
            w.at = now;
        } else {
            if self.queued.fetch_add(1, Ordering::Relaxed) >= self.cfg.queue {
                self.queued.fetch_sub(1, Ordering::Relaxed);
                drop(q);
                self.dropped.fetch_add(1, Ordering::Relaxed);
                return;
            }
            q.pending.insert(
                k,
                Write {
                    h: a.h,
                    id: a.id,
                    v4,
                    v6,
                    seeder: a.seeder,
                    completed: a.event == Event::Completed,
                    stopped,
                    at: now,
                },
            );
            q.order.push_back(k);
        }
        drop(q);
        self.signal();
    }

    /// Takes up to `n` queued writes, oldest first in each shard, a shard after another.
    fn take(&self, n: usize) -> Vec<Write> {
        let mut out = Vec::new();
        let start = self.turn.fetch_add(1, Ordering::Relaxed);
        for i in 0..SHARDS {
            if out.len() >= n {
                break;
            }
            let mut q = lock(shard(&self.queue, start.wrapping_add(i)));
            while out.len() < n {
                let Some(k) = q.order.pop_front() else { break };
                if let Some(w) = q.pending.remove(&k) {
                    self.queued.fetch_sub(1, Ordering::Relaxed);
                    out.push(w);
                }
            }
            if q.order.is_empty() {
                q.order = VecDeque::new();
            }
        }
        out
    }

    /// Puts back writes a failed round trip took, unless a later announce of the peer took
    /// their place, or they expired, or the queue is full.
    fn requeue(&self, ws: Vec<Write>, now: Instant) {
        let ttl = self.bounds().ttl;
        for w in ws {
            let k = (w.h, w.id);
            let mut q = lock(self.qshard(&w.h));
            if let Some(later) = q.pending.get_mut(&k) {
                later.completed = later.completed || (w.completed && !later.stopped);
                continue;
            }
            if now.saturating_duration_since(w.at) >= ttl {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            if self.queued.fetch_add(1, Ordering::Relaxed) >= self.cfg.queue {
                self.queued.fetch_sub(1, Ordering::Relaxed);
                self.dropped.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            q.pending.insert(k, w);
            q.order.push_back(k);
        }
    }

    fn queued(&self) -> usize {
        self.queued.load(Ordering::Relaxed)
    }

    fn lookup(&self, h: &Id) -> Option<Arc<Entry>> {
        self.cshard(h)
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(h)
            .cloned()
    }

    /// `h`'s entry, made if the cache has room, marked used `now`; `None` when it has none. A
    /// scrape makes one only while the cache is under three quarters full, so that scrapes alone
    /// cannot keep announced torrents out.
    fn entry(&self, h: &Id, announce: bool, now: Instant) -> Option<Arc<Entry>> {
        let e = match self.lookup(h) {
            Some(e) => e,
            None => {
                let mut limit = self.cfg.cache_torrents;
                if !announce {
                    limit = limit.saturating_mul(3) / 4;
                }
                // A place taken with a compare-and-swap loop: `fetch_update` is deprecated from
                // Rust 1.100 on, and `try_update` is newer than akit's oldest Rust.
                let mut n = self.entries.load(Ordering::Acquire);
                loop {
                    if n >= limit {
                        return None;
                    }
                    match self.entries.compare_exchange_weak(
                        n,
                        n.saturating_add(1),
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    ) {
                        Ok(_) => break,
                        Err(now) => n = now,
                    }
                }
                let mut sh = self
                    .cshard(h)
                    .write()
                    .unwrap_or_else(PoisonError::into_inner);
                if let Some(e) = sh.get(h) {
                    let e = Arc::clone(e);
                    drop(sh);
                    self.entries.fetch_sub(1, Ordering::AcqRel);
                    e
                } else {
                    let e = Arc::new(Entry::default());
                    sh.insert(*h, Arc::clone(&e));
                    drop(sh);
                    self.signal();
                    e
                }
            }
        };
        e.used.store(self.since(now), Ordering::Relaxed);
        Some(e)
    }

    /// The torrents whose sample is to be read, at most `max`; forgets those nobody has
    /// announced or scraped here for the peers' TTL.
    fn due(&self, now: Instant, max: usize) -> Vec<Id> {
        let ttl = nanos(self.bounds().ttl);
        let at = self.since(now);
        let refresh = self.cfg.refresh;
        let mut hs = Vec::new();
        for sh in &self.cache {
            let mut old = Vec::new();
            {
                let m = sh.read().unwrap_or_else(PoisonError::into_inner);
                for (h, e) in m.iter() {
                    if at.saturating_sub(e.used.load(Ordering::Relaxed)) >= ttl {
                        old.push(*h);
                        continue;
                    }
                    if hs.len() >= max {
                        continue;
                    }
                    if e.snap()
                        .is_none_or(|s| now.saturating_duration_since(s.at) >= refresh)
                    {
                        hs.push(*h);
                    }
                }
            }
            if !old.is_empty() {
                let mut m = sh.write().unwrap_or_else(PoisonError::into_inner);
                for h in old {
                    let gone = m
                        .get(&h)
                        .is_some_and(|e| at.saturating_sub(e.used.load(Ordering::Relaxed)) >= ttl);
                    if gone {
                        m.remove(&h);
                        self.entries.fetch_sub(1, Ordering::AcqRel);
                    }
                }
            }
        }
        hs
    }

    /// The sample of `e`, while it is fresh.
    fn fresh(&self, e: &Entry, now: Instant) -> Option<Arc<Snapshot>> {
        e.snap()
            .filter(|s| now.saturating_duration_since(s.at) <= self.stale)
    }

    /// Writes what is queued, reads the samples due, and every refresh the totals, every
    /// `sweep_every` sweeping expired torrents.
    fn cycle(
        &self,
        b: &dyn Backend,
        now: Instant,
        last_totals: &mut Option<Instant>,
        last_sweep: &mut Option<Instant>,
    ) -> Result<(), String> {
        let timeout = self.cfg.timeout;
        let deadline = || {
            Instant::now()
                .checked_add(timeout)
                .unwrap_or_else(Instant::now)
        };
        for round in 0..WRITE_ROUNDS {
            let ws = self.take(WRITE_BATCH);
            if ws.is_empty() {
                break;
            }
            let bounds = self.bounds();
            match b.write(&ws, &bounds, Instant::now(), deadline()) {
                Err(e) => {
                    self.requeue(ws, Instant::now());
                    return Err(e);
                }
                Ok(rs) => {
                    for r in rs {
                        let c = match r {
                            Outcome::Ok => &self.written,
                            Outcome::Failed => &self.failed,
                            _ => &self.refused,
                        };
                        c.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }
            if round.saturating_add(1) == WRITE_ROUNDS && self.queued() > 0 {
                self.signal();
            }
        }
        let due = self.due(now, FETCH_BATCH.saturating_mul(FETCH_ROUNDS));
        for chunk in due.chunks(FETCH_BATCH) {
            let snaps = b.fetch(chunk, self.cfg.cache_peers, Instant::now(), deadline())?;
            for (h, s) in chunk.iter().zip(snaps) {
                if let (Some(e), Some(s)) = (self.lookup(h), s) {
                    *e.snap.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(s));
                }
            }
        }
        if last_totals.is_none_or(|t| now.saturating_duration_since(t) >= self.cfg.refresh) {
            let (t, p) = b.totals(deadline())?;
            self.torrents.store(t, Ordering::Relaxed);
            self.peers.store(p, Ordering::Relaxed);
            self.read.store(true, Ordering::Relaxed);
            *last_totals = Some(now);
        }
        if last_sweep.is_none_or(|t| now.saturating_duration_since(t) >= self.cfg.sweep_every) {
            for _ in 0..SWEEP_ROUNDS {
                if b.sweep(SWEEP_BATCH, deadline())? < SWEEP_BATCH {
                    break;
                }
            }
            *last_sweep = Some(now);
        }
        Ok(())
    }

    /// The store's thread: every round trip to the shared storage, until stopped.
    fn run(&self, b: &dyn Backend) {
        let tick = self
            .cfg
            .refresh
            .checked_div(5)
            .unwrap_or_default()
            .max(Duration::from_millis(20))
            .min(Duration::from_secs(1));
        let (mut last_totals, mut last_sweep) = (None, None);
        let mut retry: Option<Instant> = None;
        let mut backoff = Duration::ZERO;
        loop {
            self.turn_done();
            {
                let w = lock(&self.wake);
                if !self.woken.load(Ordering::Acquire) && !self.stop.load(Ordering::Acquire) {
                    drop(
                        self.cv
                            .wait_timeout(w, tick)
                            .unwrap_or_else(PoisonError::into_inner),
                    );
                } else {
                    drop(w);
                }
                self.woken.store(false, Ordering::Release);
            }
            if self.stop.load(Ordering::Acquire) {
                return;
            }
            let now = Instant::now();
            if retry.is_some_and(|r| now < r) {
                continue;
            }
            let res = self.cycle(b, now, &mut last_totals, &mut last_sweep);
            if self.stop.load(Ordering::Acquire) {
                return;
            }
            match res {
                Err(e) => {
                    let mut last = lock(&self.last_err);
                    if self.reachable.load(Ordering::Relaxed) || last.as_deref() != Some(&e) {
                        akit_observe::warn!(
                            Bittorrent,
                            "the shared tracker store ({}) is unreachable, answering from memory: {e}",
                            self.kind
                        );
                    }
                    *last = Some(e);
                    drop(last);
                    self.reachable.store(false, Ordering::Relaxed);
                    let cap = self
                        .cfg
                        .refresh
                        .max(Duration::from_secs(1))
                        .min(Duration::from_secs(10));
                    backoff = backoff
                        .saturating_mul(2)
                        .max(Duration::from_millis(100))
                        .min(cap);
                    retry = Instant::now().checked_add(backoff);
                }
                Ok(()) => {
                    if !self.reachable.load(Ordering::Relaxed) {
                        if lock(&self.last_err).is_some() {
                            akit_observe::info!(
                                Bittorrent,
                                "the shared tracker store ({}) is reachable again",
                                self.kind
                            );
                        }
                        self.reachable.store(true, Ordering::Relaxed);
                    }
                    backoff = Duration::ZERO;
                    retry = None;
                }
            }
        }
    }
}

impl SharedStore {
    /// A store on `b`, its thread started.
    pub(crate) fn start(b: Arc<dyn Backend>, cfg: Config) -> Result<SharedStore, String> {
        let inner = Arc::new(Inner::new(Arc::clone(&b), cfg));
        let i2 = Arc::clone(&inner);
        std::thread::Builder::new()
            .name("akit-bt-store".to_owned())
            .spawn(move || {
                i2.run(&*b);
                // Closed here, off any I/O thread: the backend's connections and engine.
                let own = lock(&i2.backend).take();
                b.close();
                drop(own);
                drop(b);
            })
            .map_err(|e| format!("its thread: {e}"))?;
        Ok(SharedStore { inner })
    }

    /// A store without its thread, for its parts to be tested one at a time.
    #[cfg(test)]
    pub(crate) fn bare(b: Arc<dyn Backend>, cfg: Config) -> SharedStore {
        SharedStore {
            inner: Arc::new(Inner::new(b, cfg)),
        }
    }

    /// Waits for the store's thread to end a turn (a cycle, or a wait for one), at most
    /// `timeout`.
    #[cfg(test)]
    pub(crate) fn wait_turn(&self, timeout: Duration) {
        let t = lock(&self.inner.turns);
        let now = *t;
        let _ = self
            .inner
            .turned
            .wait_timeout_while(t, timeout, |t| *t == now)
            .unwrap_or_else(PoisonError::into_inner);
    }

    /// The shared storage's kind.
    #[cfg(test)]
    pub(crate) fn kind(&self) -> &'static str {
        self.inner.kind
    }

    /// Stops the store's thread, which cuts no round trip short but ends after it (within
    /// `request_timeout`) and closes the backend's connections. What is queued is not written;
    /// the peers this instance shared stay in the shared storage until they expire. Never waits.
    pub(crate) fn close(&self) {
        self.inner.stop.store(true, Ordering::Release);
        self.inner.woken.store(true, Ordering::Release);
        let _g = lock(&self.inner.wake);
        self.inner.cv.notify_all();
    }

    /// Answers the announce `a`, which the instance's own store answered `local`: with the
    /// peers of the torrent's sample first, then the instance's own, and the larger counts; and
    /// queues it for the shared storage.
    pub(crate) fn announce(&self, local: AnnounceResponse, a: &Announce) -> AnnounceResponse {
        let s = &self.inner;
        let now = Instant::now();
        s.enqueue(a, now);
        let e = if a.event == Event::Stopped {
            s.lookup(&a.h)
        } else {
            s.entry(&a.h, true, now)
        };
        match e.and_then(|e| s.fresh(&e, now)) {
            Some(sn) => merge(local, &sn, a, now, &mut rand_below),
            None => local,
        }
    }

    /// The counts of `h`, the instance's own `local` (`tracked` when it has the torrent) or the
    /// sample's, the larger; whether either has peers.
    pub(crate) fn scrape(&self, h: &Id, local: Counts, tracked: bool) -> (Counts, bool) {
        let s = &self.inner;
        let now = Instant::now();
        match s.entry(h, false, now).and_then(|e| s.fresh(&e, now)) {
            Some(sn) => (local.max(sn.counts), tracked || sn.counts.any()),
            None => (local, tracked),
        }
    }

    /// Calls `f` with each torrent the shared storage keeps with peers, of every instance, and
    /// its counts, until `f` returns false; when the storage cannot be read before any was
    /// given, with this instance's own torrents of `local`. It waits for the storage: call it
    /// off an I/O thread (the logical pool's).
    pub(crate) fn range(&self, local: &TrackerServer, f: &mut dyn FnMut(Id, Counts) -> bool) {
        let b = lock(&self.inner.backend).clone();
        let mut given = false;
        let err = match &b {
            Some(b) => {
                let deadline = Instant::now()
                    .checked_add(RANGE_TIMEOUT)
                    .unwrap_or_else(Instant::now);
                b.scan(deadline, self.inner.cfg.timeout, &mut |h, c| {
                    given = true;
                    f(h, c)
                })
                .err()
            }
            None => Some("the store is closed".to_owned()),
        };
        drop(b);
        let Some(e) = err else { return };
        akit_observe::warn!(
            Bittorrent,
            "listing the shared tracker store's torrents: {e}"
        );
        if !given {
            local.range(|h, st| {
                f(
                    h.0,
                    Counts {
                        complete: st.complete,
                        incomplete: st.incomplete,
                        downloaded: st.downloaded,
                    },
                )
            });
        }
    }

    /// Changes the bounds and the peers' TTL of the writes from now on; peers already shared
    /// keep their expiry.
    pub(crate) fn set_bounds(&self, b: Bounds) {
        *self
            .inner
            .bounds
            .write()
            .unwrap_or_else(PoisonError::into_inner) = b;
    }

    /// The torrents and peers the shared storage keeps, of every instance, as last read; this
    /// instance's own (`local`) until it has been read, and while it cannot be.
    pub(crate) fn totals(&self, local: (usize, usize)) -> (usize, usize) {
        let s = &self.inner;
        if s.read.load(Ordering::Relaxed) && s.reachable.load(Ordering::Relaxed) {
            (
                s.torrents.load(Ordering::Relaxed),
                s.peers.load(Ordering::Relaxed),
            )
        } else {
            local
        }
    }

    /// How the store is doing; `local`, this instance's own torrents and peers.
    pub(crate) fn status(&self, local: (usize, usize)) -> Status {
        let s = &self.inner;
        let reachable = s.reachable.load(Ordering::Relaxed);
        Status {
            kind: s.kind,
            reachable,
            error: if reachable {
                String::new()
            } else {
                lock(&s.last_err).clone().unwrap_or_default()
            },
            torrents: s.torrents.load(Ordering::Relaxed),
            peers: s.peers.load(Ordering::Relaxed),
            local_torrents: local.0,
            local_peers: local.1,
            queued: s.queued(),
            cached: s.entries.load(Ordering::Relaxed),
            written: s.written.load(Ordering::Relaxed),
            dropped: s.dropped.load(Ordering::Relaxed),
            refused: s.refused.load(Ordering::Relaxed),
            failed: s.failed.load(Ordering::Relaxed),
        }
    }
}

/// A random number below `n` (0 for `n` 0), of a generator of each thread's, seeded once.
fn rand_below(n: usize) -> usize {
    use std::cell::Cell;
    thread_local! {
        static STATE: Cell<u64> = const { Cell::new(0) };
    }
    let x = STATE
        .try_with(|s| {
            let mut x = s.get();
            if x == 0 {
                let mut b = [0u8; 8];
                let _ = akio_crypto::rand::fill_random(&mut b);
                x = u64::from_le_bytes(b) | 1;
            }
            // xorshift64
            x ^= x.wrapping_shl(13);
            x ^= x.wrapping_shr(7);
            x ^= x.wrapping_shl(17);
            s.set(x);
            x
        })
        .unwrap_or(1);
    match u64::try_from(n) {
        Ok(0) | Err(_) => 0,
        Ok(n) => usize::try_from(x.checked_rem(n).unwrap_or(0)).unwrap_or(0),
    }
}

fn gcd(mut a: usize, mut b: usize) -> usize {
    while b != 0 {
        (a, b) = (b, a.checked_rem(b).unwrap_or(0));
    }
    a
}

/// Answers `a` with the peers of `sn` first, then those of `local`, the instance's own, that
/// `sn` lacks (by address: akio's answer carries no peer IDs), and the larger counts.
pub(crate) fn merge(
    mut local: AnnounceResponse,
    sn: &Snapshot,
    a: &Announce,
    now: Instant,
    rand: &mut dyn FnMut(usize) -> usize,
) -> AnnounceResponse {
    let own = Counts {
        complete: local.seeders.unwrap_or(0),
        incomplete: local.leechers.unwrap_or(0),
        downloaded: 0,
    }
    .max(sn.counts);
    local.seeders = Some(own.complete);
    local.leechers = Some(own.incomplete);
    let [leechers, seeders] = &sn.lists;
    let mut n = leechers.len();
    if !a.seeder {
        n = n.saturating_add(seeders.len());
    }
    if n == 0 || a.want == 0 || !a.want_v4 && !a.want_v6 {
        return local;
    }
    let mut peers: Vec<SocketAddr> =
        Vec::with_capacity(a.want.min(n.saturating_add(local.peers.len())));
    let mut seen: Vec<Id> = Vec::with_capacity(a.want.min(n));
    // A random walk of the sample, as fit's: from a random start, by a random stride prime to
    // their number.
    let start = rand(n);
    let mut stride = 1;
    if n > 2 {
        for _ in 0..8 {
            let st = rand(n.saturating_sub(1)).saturating_add(1);
            if gcd(st, n) == 1 {
                stride = st;
                break;
            }
        }
    }
    let mut k = start;
    for _ in 0..n {
        if peers.len() >= a.want {
            break;
        }
        let p = match leechers.get(k) {
            Some(p) => Some(p),
            None => seeders.get(k.saturating_sub(leechers.len())),
        };
        k = k.saturating_add(stride).checked_rem(n).unwrap_or(0);
        let Some(p) = p else { continue };
        if p.id == a.id || now >= p.expires || seen.contains(&p.id) {
            continue;
        }
        let mut added = false;
        if a.want_v4 {
            if let Some(v4) = p.v4 {
                peers.push(SocketAddr::V4(v4));
                added = true;
            }
        }
        if a.want_v6 && peers.len() < a.want {
            if let Some(v6) = p.v6 {
                peers.push(SocketAddr::V6(v6));
                added = true;
            }
        }
        if added {
            seen.push(p.id);
        }
    }
    for p in std::mem::take(&mut local.peers) {
        if peers.len() >= a.want {
            break;
        }
        let canon = addr_of(p.ip(), p.port());
        if !peers.iter().any(|q| addr_of(q.ip(), q.port()) == canon) {
            peers.push(p);
        }
    }
    local.peers = peers;
    local
}

/// The address of `ip` and `port`, its IPv4-mapped form as IPv4.
pub(crate) fn addr_of(ip: IpAddr, port: u16) -> SocketAddr {
    SocketAddr::new(ip.to_canonical(), port)
}

#[cfg(test)]
pub(super) mod tests;
