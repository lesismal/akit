//! fit's `sharedstore` tests, ported (I159): the cases of `cases_test.go` against the fake
//! shared storage of `fake_test.go` and against a stand-in Redis on port 0 (`standin`, which
//! runs fit's scripts' semantics), never a real Redis; the store's parts one at a time
//! (`store_test.go`, `edges_test.go`); the Redis codecs (`redis_test.go`).
//!
//! Every wait is for a turn of a store's thread, within a deadline: no sleeps.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

pub(crate) mod standin;

use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use akio_bittorrent::metainfo::InfoHash;
use akio_bittorrent::tracker::{
    AnnounceRequest, AnnounceResponse, Event, TrackerConfig, TrackerServer,
};

use super::{
    Announce, Backend, Bounds, Config, Counts, Id, Outcome, RemotePeer, SharedStore, Snapshot,
    WRITE_BATCH, WRITE_ROUNDS, Write, merge,
};

// ---------------------------------------------------------------------------------------------
// Helpers

pub(super) fn hash_of(s: &str) -> Id {
    let mut h = [0u8; 20];
    let n = s.len().min(20);
    h[..n].copy_from_slice(&s.as_bytes()[..n]);
    h
}

fn peer_id(i: usize) -> Id {
    let s = format!("-FB0001-{i:012}");
    let mut id = [0u8; 20];
    id.copy_from_slice(s.as_bytes());
    id
}

/// Peer `i`'s IPv4 address, 10.0.x.y:6881.
fn v4_of(i: usize) -> SocketAddr {
    SocketAddr::from(([10, 0, (i >> 8) as u8, i as u8], 6881))
}

/// Peer `i`'s IPv6 address, [2001:db8::i]:6881.
fn v6_of(i: usize) -> SocketAddr {
    SocketAddr::new(
        IpAddr::V6(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, i as u16)),
        6881,
    )
}

/// The peer an address of [`v4_of`] or [`v6_of`] is.
fn peer_of(a: &SocketAddr) -> usize {
    match a.ip().to_canonical() {
        IpAddr::V4(v) => {
            let o = v.octets();
            usize::from(o[2]) << 8 | usize::from(o[3])
        }
        IpAddr::V6(v) => usize::from(v.segments()[7]),
    }
}

/// Peer `i`'s announce of `h` from 10.0.0.i, a seeder or not, wanting 50 IPv4 peers.
fn ann(h: Id, i: usize, seeder: bool, event: Event) -> Announce {
    Announce {
        h,
        id: peer_id(i),
        addr: v4_of(i),
        seeder,
        event,
        want: 50,
        want_v4: true,
        want_v6: false,
    }
}

/// The peers of an answer, sorted, each once.
fn ids(peers: &[SocketAddr]) -> Vec<usize> {
    let mut out: Vec<usize> = peers.iter().map(peer_of).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// The tracker's default bounds.
fn bounds() -> Bounds {
    Bounds {
        torrents: akit_config::bittorrent::DEFAULT_BT_TRACKER_MAX_TORRENTS,
        per_torrent: akit_config::bittorrent::DEFAULT_BT_TRACKER_MAX_PEERS_PER_TORRENT,
        peers: akit_config::bittorrent::DEFAULT_BT_TRACKER_MAX_PEERS,
        ttl: akit_config::bittorrent::DEFAULT_BT_TRACKER_PEER_TTL,
    }
}

/// Refreshes often, for tests; sweeps every 100ms.
fn fast_config() -> Config {
    Config {
        bounds: bounds(),
        refresh: Duration::from_millis(50),
        timeout: Duration::from_secs(5),
        queue: 65_536,
        cache_torrents: 4096,
        cache_peers: 100,
        sweep_every: Duration::from_millis(100),
    }
}

/// [`fast_config`] with peers expiring in a second.
fn ttl_config() -> Config {
    let mut c = fast_config();
    c.bounds.ttl = Duration::from_secs(1);
    c
}

fn tracker_config(b: Bounds) -> TrackerConfig {
    let mut c = TrackerConfig::default();
    c.max_swarms = b.torrents;
    c.max_peers_per_swarm = b.per_torrent;
    c.max_total_peers = b.peers;
    c.peer_ttl = b.ttl;
    c.max_peers = 1000;
    c
}

/// An instance: its own swarms, and the shared store, as the role holds them.
pub(super) struct Inst {
    server: TrackerServer,
    store: SharedStore,
}

impl Inst {
    fn new(store: SharedStore, cfg: &Config) -> Inst {
        Inst {
            server: TrackerServer::new(tracker_config(cfg.bounds)),
            store,
        }
    }

    /// `a` as the role serves it: the instance's own answer, then the shared store's.
    fn announce(&self, a: &Announce) -> Result<AnnounceResponse, String> {
        let left = if a.seeder { 0 } else { 100 };
        let mut req = AnnounceRequest::new(InfoHash(a.h), a.id, a.addr.port(), left);
        req.event = a.event;
        req.num_want = i32::try_from(a.want).unwrap();
        let r = self
            .server
            .announce(a.addr.ip(), &req)
            .map_err(|e| e.to_string())?;
        let mut r = self.store.announce(r, a);
        r.peers.retain(|p| {
            if p.ip().to_canonical().is_ipv4() {
                a.want_v4
            } else {
                a.want_v6
            }
        });
        Ok(r)
    }

    fn must(&self, a: &Announce) -> AnnounceResponse {
        self.announce(a).unwrap()
    }

    fn scrape(&self, h: &Id) -> (Counts, bool) {
        let st = self.server.stats(&InfoHash(*h));
        let c = Counts {
            complete: st.complete,
            incomplete: st.incomplete,
            downloaded: st.downloaded,
        };
        self.store.scrape(h, c, c.any())
    }

    fn local(&self) -> (usize, usize) {
        (self.server.swarms(), self.server.peers())
    }

    fn torrents(&self) -> usize {
        self.store.totals(self.local()).0
    }

    fn peers(&self) -> usize {
        self.store.totals(self.local()).1
    }

    fn status(&self) -> super::Status {
        self.store.status(self.local())
    }

    fn range(&self, f: &mut dyn FnMut(Id, Counts) -> bool) {
        self.store.range(&self.server, f);
    }

    fn set_bounds(&self, b: Bounds) {
        self.server.set_config(tracker_config(b));
        self.store.set_bounds(b);
    }
}

/// Waits until `cond`, for a turn of `s`'s thread at a time, a minute at most.
fn wait_until(s: &Inst, what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !cond() {
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(!left.is_zero(), "timed out waiting for {what}");
        s.store.wait_turn(left.min(Duration::from_secs(1)));
    }
}

/// Waits until `s` has written `n` announces, refused ones counted, and none waits.
fn wait_written(s: &Inst, n: u64) {
    wait_until(s, "the announces to be written", || {
        let st = s.status();
        st.written + st.refused + st.failed >= n && st.queued == 0
    });
}

// ---------------------------------------------------------------------------------------------
// The fake shared storage (fit's fake_test.go)

/// A shared storage in memory with the semantics of the Redis scripts, for the store's logic to
/// be tested without Redis; each instance has a [`FakeBackend`] on it.
#[derive(Default)]
pub(super) struct FakeShared {
    state: Mutex<FakeState>,
    /// Every call fails.
    down: AtomicBool,
    /// Every write is answered with an error.
    failing: AtomicBool,
}

#[derive(Default)]
struct FakeState {
    torrents: HashMap<Id, FakeSwarm>,
    peers: usize,
}

#[derive(Default)]
struct FakeSwarm {
    peers: HashMap<Id, FakePeer>,
    downloaded: u32,
}

struct FakePeer {
    v4: Option<std::net::SocketAddrV4>,
    v6: Option<std::net::SocketAddrV6>,
    seeder: bool,
    expires: Instant,
}

const DOWN: &str = "fake: the store is down";

impl FakeShared {
    fn set_down(&self, down: bool) {
        self.down.store(down, Ordering::SeqCst);
    }

    fn check(&self) -> Result<(), String> {
        if self.down.load(Ordering::SeqCst) {
            return Err(DOWN.to_owned());
        }
        Ok(())
    }
}

impl FakeState {
    fn prune(&mut self, h: &Id, now: Instant) {
        let Some(sw) = self.torrents.get_mut(h) else {
            return;
        };
        let before = sw.peers.len();
        sw.peers.retain(|_, p| now < p.expires);
        self.peers -= before - sw.peers.len();
        if sw.peers.is_empty() {
            self.torrents.remove(h);
        }
    }

    fn sample(&self, h: &Id, peers: usize, now: Instant) -> Snapshot {
        let mut sn = Snapshot {
            at: now,
            counts: Counts::default(),
            lists: [Vec::new(), Vec::new()],
        };
        let Some(sw) = self.torrents.get(h) else {
            return sn;
        };
        sn.counts.downloaded = sw.downloaded;
        for (id, p) in &sw.peers {
            if now >= p.expires {
                continue;
            }
            let k = usize::from(p.seeder);
            if p.seeder {
                sn.counts.complete += 1;
            } else {
                sn.counts.incomplete += 1;
            }
            sn.lists[k].push(RemotePeer {
                id: *id,
                v4: p.v4,
                v6: p.v6,
                expires: p.expires,
            });
        }
        for l in &mut sn.lists {
            // HashMap's order is random enough for a sample.
            l.truncate(peers);
        }
        sn
    }
}

/// An instance's backend on a [`FakeShared`].
pub(super) struct FakeBackend(pub(super) Arc<FakeShared>);

impl Backend for FakeBackend {
    fn kind(&self) -> &'static str {
        "fake"
    }

    fn write(
        &self,
        ws: &[Write],
        b: &Bounds,
        _now: Instant,
        _deadline: Instant,
    ) -> Result<Vec<Outcome>, String> {
        self.0.check()?;
        let failing = self.0.failing.load(Ordering::SeqCst);
        let mut f = self.0.state.lock().unwrap();
        let clock = Instant::now();
        let mut out = Vec::with_capacity(ws.len());
        for w in ws {
            if failing {
                out.push(Outcome::Failed);
                continue;
            }
            f.prune(&w.h, clock);
            let exists = f
                .torrents
                .get(&w.h)
                .is_some_and(|sw| sw.peers.contains_key(&w.id));
            if w.stopped {
                if exists {
                    let sw = f.torrents.get_mut(&w.h).unwrap();
                    sw.peers.remove(&w.id);
                    let empty = sw.peers.is_empty();
                    f.peers -= 1;
                    if empty {
                        f.torrents.remove(&w.h);
                    }
                }
                out.push(Outcome::Ok);
                continue;
            }
            let expires = w.at + b.ttl;
            if clock >= expires {
                out.push(Outcome::Ok);
                continue;
            }
            if !exists {
                let swarm = f.torrents.get(&w.h).map(|sw| sw.peers.len());
                let refused = match swarm {
                    None if f.torrents.len() >= b.torrents => Some(Outcome::Full),
                    Some(n) if n >= b.per_torrent => Some(Outcome::SwarmFull),
                    _ if f.peers >= b.peers => Some(Outcome::PeersFull),
                    _ => None,
                };
                if let Some(r) = refused {
                    out.push(r);
                    continue;
                }
                f.peers += 1;
                f.torrents.entry(w.h).or_default().peers.insert(
                    w.id,
                    FakePeer {
                        v4: None,
                        v6: None,
                        seeder: false,
                        expires,
                    },
                );
            }
            let sw = f.torrents.get_mut(&w.h).unwrap();
            let was_seeder = sw.peers.get(&w.id).is_some_and(|p| p.seeder);
            if w.completed && w.seeder && !was_seeder {
                sw.downloaded += 1;
            }
            let p = sw.peers.get_mut(&w.id).unwrap();
            p.v4 = w.v4;
            p.v6 = w.v6;
            p.seeder = w.seeder;
            p.expires = expires;
            out.push(Outcome::Ok);
        }
        Ok(out)
    }

    fn fetch(
        &self,
        hs: &[Id],
        peers: usize,
        now: Instant,
        _deadline: Instant,
    ) -> Result<Vec<Option<Snapshot>>, String> {
        self.0.check()?;
        let f = self.0.state.lock().unwrap();
        Ok(hs.iter().map(|h| Some(f.sample(h, peers, now))).collect())
    }

    fn totals(&self, _deadline: Instant) -> Result<(usize, usize), String> {
        self.0.check()?;
        let f = self.0.state.lock().unwrap();
        Ok((f.torrents.len(), f.peers))
    }

    fn sweep(&self, max: usize, _deadline: Instant) -> Result<usize, String> {
        self.0.check()?;
        let mut f = self.0.state.lock().unwrap();
        let now = Instant::now();
        let hs: Vec<Id> = f.torrents.keys().copied().collect();
        let mut n = 0;
        for h in hs {
            if n >= max {
                break;
            }
            let before = f.torrents.len();
            f.prune(&h, now);
            if f.torrents.len() < before {
                n += 1;
            }
        }
        Ok(n)
    }

    fn scan(
        &self,
        _deadline: Instant,
        _timeout: Duration,
        f: &mut dyn FnMut(Id, Counts) -> bool,
    ) -> Result<(), String> {
        self.0.check()?;
        let items: Vec<(Id, Counts)> = {
            let s = self.0.state.lock().unwrap();
            let now = Instant::now();
            s.torrents
                .keys()
                .map(|h| (*h, s.sample(h, 0, now).counts))
                .filter(|(_, c)| c.any())
                .collect()
        };
        for (h, c) in items {
            if !f(h, c) {
                return Ok(());
            }
        }
        Ok(())
    }

    fn close(&self) {}
}

fn open_fake(f: &Arc<FakeShared>, cfg: Config) -> Inst {
    let s = SharedStore::start(Arc::new(FakeBackend(Arc::clone(f))), cfg.clone()).unwrap();
    Inst::new(s, &cfg)
}

/// A store without its thread on a fake, for its parts to be tested one at a time.
fn bare(cfg: Config) -> SharedStore {
    SharedStore::bare(Arc::new(FakeBackend(Arc::default())), cfg)
}

// ---------------------------------------------------------------------------------------------
// The cases (fit's cases_test.go), against the fake and the stand-in Redis

/// Two instances on one store see each other's peers, a seeder gets leechers only, and scrapes
/// count the peers and completed downloads of both.
pub(super) fn two_trackers(open: &dyn Fn(Config) -> Inst) {
    let (a, b) = (open(fast_config()), open(fast_config()));
    let h = hash_of("two trackers");
    a.must(&ann(h, 1, true, Event::Started));
    a.must(&ann(h, 2, false, Event::Started));
    a.must(&ann(h, 3, false, Event::Started));
    wait_written(&a, 3);

    // b's first answer has its own peers only; once its sample is read, a's too.
    wait_until(&b, "b to hand out a's peers", || {
        ids(&b.must(&ann(h, 4, false, Event::None)).peers) == [1, 2, 3]
    });
    wait_written(&b, 1);
    wait_until(&b, "b to count every peer", || {
        let r = b.must(&ann(h, 4, false, Event::None));
        r.seeders == Some(1) && r.leechers == Some(3)
    });
    // A seeder gets leechers only, of both instances.
    wait_until(&b, "a seeder on b to get the leechers", || {
        ids(&b.must(&ann(h, 5, true, Event::Started)).peers) == [2, 3, 4]
    });
    wait_until(&a, "a to scrape both instances' peers", || {
        let (c, ok) = a.scrape(&h);
        ok && c.complete == 2 && c.incomplete == 3
    });
    // A completed download on a counts on b; a stopped peer leaves.
    a.must(&ann(h, 2, true, Event::Completed));
    a.must(&ann(h, 3, false, Event::Stopped));
    wait_until(&b, "b to count the completed download and the stop", || {
        let (c, ok) = b.scrape(&h);
        ok && c.downloaded == 1 && c.complete == 3 && c.incomplete == 1
    });
    wait_until(&b, "b to stop handing out the stopped peer", || {
        ids(&b.must(&ann(h, 4, false, Event::None)).peers) == [1, 2, 5]
    });
    wait_until(&b, "the totals", || {
        b.torrents() == 1 && b.peers() == 4 && a.peers() == 4
    });
    let st = b.status();
    assert!(
        st.reachable
            && st.error.is_empty()
            && st.torrents == 1
            && st.peers == 4
            && st.local_peers == 2
            && st.cached == 1,
        "b's status {st:?}"
    );
}

/// The bounds hold for all instances together, refused announces are still answered, and
/// raised bounds take the next ones.
pub(super) fn shared_bounds(open: &dyn Fn(Config) -> Inst) {
    let mut cfg = fast_config();
    cfg.bounds = Bounds {
        torrents: 2,
        per_torrent: 2,
        peers: 3,
        ttl: bounds().ttl,
    };
    let (a, b) = (open(cfg.clone()), open(cfg));
    let (h1, h2, h3) = (
        hash_of("bounds 1"),
        hash_of("bounds 2"),
        hash_of("bounds 3"),
    );
    a.must(&ann(h1, 1, false, Event::Started));
    a.must(&ann(h1, 2, false, Event::Started));
    wait_written(&a, 2);
    b.must(&ann(h2, 3, false, Event::Started));
    wait_written(&b, 1);
    b.must(&ann(h3, 4, false, Event::Started)); // a third torrent
    a.must(&ann(h1, 5, false, Event::Started)); // a third peer of h1
    b.must(&ann(h2, 6, false, Event::Started)); // a fourth peer
    wait_written(&a, 3);
    wait_written(&b, 3);
    let (sa, sb) = (a.status(), b.status());
    assert!(
        sa.written == 2 && sa.refused == 1 && sb.written == 1 && sb.refused == 2,
        "a {sa:?}, b {sb:?}"
    );
    wait_until(&a, "the totals", || a.torrents() == 2 && a.peers() == 3);
    // Raised bounds take the next ones.
    a.set_bounds(Bounds {
        torrents: 3,
        per_torrent: 3,
        peers: 10,
        ttl: bounds().ttl,
    });
    a.must(&ann(h3, 7, false, Event::Started));
    wait_written(&a, 4);
    assert_eq!(a.status().written, 3, "after raising the bounds");
    wait_until(&a, "the totals", || a.torrents() == 3 && a.peers() == 4);
}

/// Shared peers expire after their TTL and their torrents are swept.
pub(super) fn expiry(open: &dyn Fn(Config) -> Inst) {
    let (a, b) = (open(ttl_config()), open(ttl_config()));
    let h = hash_of("expiry");
    a.must(&ann(h, 1, true, Event::Started));
    wait_written(&a, 1);
    wait_until(&b, "b to see the peer", || {
        let (c, ok) = b.scrape(&h);
        ok && c.complete == 1
    });
    wait_until(&b, "the peer to expire", || !b.scrape(&h).1);
    wait_until(&b, "the torrent to be swept", || {
        let st = b.status();
        st.torrents == 0 && st.peers == 0
    });
}

/// Lists every instance's torrents, and stops when told.
pub(super) fn range(open: &dyn Fn(Config) -> Inst) {
    let (a, b) = (open(fast_config()), open(fast_config()));
    let mut want = BTreeMap::new();
    for i in 0..5u8 {
        let h = hash_of(&format!("range {}", char::from(b'a' + i)));
        a.must(&ann(h, 1, true, Event::Started));
        a.must(&ann(h, 2, false, Event::Started));
        want.insert(
            h,
            Counts {
                complete: 1,
                incomplete: 1,
                downloaded: 0,
            },
        );
    }
    let h = hash_of("range on b");
    b.must(&ann(h, 3, false, Event::Started));
    want.insert(
        h,
        Counts {
            complete: 0,
            incomplete: 1,
            downloaded: 0,
        },
    );
    wait_written(&a, 10);
    wait_written(&b, 1);
    let mut got = BTreeMap::new();
    a.range(&mut |h, c| {
        got.insert(h, c);
        true
    });
    assert_eq!(got, want);
    let mut n = 0;
    b.range(&mut |_, _| {
        n += 1;
        n < 2
    });
    assert_eq!(n, 2, "Range went on after false");
}

/// The families a peer wants, numwant, and a peer of port 0 that is not shared. A peer
/// announces from one address (akio's store keeps one per peer): an IPv4 seeder, an IPv6 one,
/// and a leecher of port 0.
pub(super) fn addresses(open: &dyn Fn(Config) -> Inst) {
    let (a, b) = (open(fast_config()), open(fast_config()));
    let h = hash_of("addresses");
    a.must(&ann(h, 1, true, Event::Started));
    let mut only6 = ann(h, 2, true, Event::Started);
    only6.addr = v6_of(2);
    a.must(&only6);
    let mut no_port = ann(h, 3, false, Event::Started);
    no_port.addr = SocketAddr::from(([10, 0, 0, 3], 0));
    a.must(&no_port);
    wait_written(&a, 2);
    assert_eq!(a.status().written, 2, "the peer of port 0 was shared");
    let mut want6 = ann(h, 9, false, Event::None);
    want6.addr = v6_of(9);
    (want6.want_v4, want6.want_v6) = (false, true);
    wait_until(&b, "IPv6 peers", || {
        let r = b.must(&want6);
        r.peers.len() == 1 && r.peers[0] == v6_of(2)
    });
    let want4 = ann(h, 9, false, Event::None);
    let r = b.must(&want4);
    assert!(
        r.peers.len() == 1 && r.peers[0] == v4_of(1),
        "IPv4 peers {:?}",
        r.peers
    );
    let mut both = want4.clone();
    (both.want_v6, both.want) = (true, 1);
    assert_eq!(b.must(&both).peers.len(), 1, "numwant 1");
    both.want = 0;
    let r = b.must(&both);
    assert!(
        r.peers.is_empty() && r.seeders == Some(2),
        "numwant 0: {r:?}"
    );
}

/// While the shared storage cannot be reached announces are answered from memory and queued,
/// and written once it is back.
pub(super) fn unreachable(open: &dyn Fn(Config) -> Inst, up: &dyn Fn(bool)) {
    let mut cfg = fast_config();
    cfg.timeout = Duration::from_millis(300);
    let a = open(cfg.clone());
    wait_until(&a, "the store to be reachable", || a.status().reachable);
    up(false);
    struct Restore<'a>(&'a dyn Fn(bool), bool);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            if !self.1 {
                (self.0)(true);
            }
        }
    }
    let mut restore = Restore(up, false);
    let h = hash_of("unreachable");
    a.must(&ann(h, 1, true, Event::Started));
    let r = a.must(&ann(h, 2, false, Event::Started));
    assert_eq!(ids(&r.peers), [1], "answered from memory");
    wait_until(&a, "the store to be unreachable", || {
        let st = a.status();
        !st.reachable && !st.error.is_empty()
    });
    wait_until(&a, "the announces to wait", || {
        let st = a.status();
        st.queued == 2 && st.written == 0
    });
    // Its own numbers while the shared ones cannot be read.
    assert_eq!(
        (a.torrents(), a.peers()),
        (1, 2),
        "totals while unreachable"
    );
    up(true);
    restore.1 = true;
    wait_written(&a, 2);
    wait_until(&a, "the store to be reachable again", || {
        a.status().reachable
    });
    let b = open(cfg);
    wait_until(&b, "another instance to see the peers", || {
        let (c, ok) = b.scrape(&h);
        ok && c.complete == 1 && c.incomplete == 1
    });
}

/// A case, given how to open an instance on its shared storage.
type Case = fn(&dyn Fn(Config) -> Inst);

/// The cases that run at the same time, each on a storage (or a prefix) of its own.
const CASES: [(&str, Case); 5] = [
    ("two trackers", two_trackers),
    ("bounds", shared_bounds),
    ("expiry", expiry),
    ("range", range),
    ("addresses", addresses),
];

// ---------------------------------------------------------------------------------------------
// The tests against the fake (fit's store_test.go)

/// fit's `TestFake`: the cases against the fake shared storage.
#[test]
fn fake() {
    std::thread::scope(|s| {
        for (name, case) in CASES {
            std::thread::Builder::new()
                .name(format!("fake: {name}"))
                .spawn_scoped(s, move || {
                    let f = Arc::new(FakeShared::default());
                    case(&|cfg| open_fake(&f, cfg));
                })
                .unwrap();
        }
        let f = Arc::new(FakeShared::default());
        unreachable(&|cfg| open_fake(&f, cfg), &|up| f.set_down(!up));
    });
}

/// fit's `TestQueue`: a peer's announces take one place in the queue, a completed download is
/// kept through later announces but not through a stop, the queue's bound drops what is past
/// it, and a port of 0 is not queued.
#[test]
fn queue() {
    let mut cfg = fast_config();
    cfg.queue = 2;
    let s = bare(cfg);
    let q = &s.inner;
    let h = hash_of("queue");
    let now = Instant::now();
    q.enqueue(&ann(h, 1, false, Event::Started), now);
    q.enqueue(&ann(h, 1, true, Event::Completed), now);
    q.enqueue(&ann(h, 1, true, Event::None), now);
    let mut from6 = ann(h, 2, false, Event::Started);
    from6.addr = v6_of(2);
    q.enqueue(&from6, now);
    q.enqueue(&ann(h, 2, false, Event::None), now);
    q.enqueue(&ann(h, 3, false, Event::Started), now); // past the bound
    let mut no_port = ann(h, 4, false, Event::Started);
    no_port.addr = SocketAddr::from(([10, 0, 0, 4], 0));
    q.enqueue(&no_port, now);
    assert_eq!((q.queued(), q.dropped.load(Ordering::Relaxed)), (2, 1));
    let ws = q.take(10);
    assert_eq!(ws.len(), 2);
    assert!(
        ws[0].id == peer_id(1) && ws[0].completed && ws[0].seeder,
        "{:?}",
        ws[0]
    );
    assert_eq!(ws[1].v6.map(SocketAddr::V6), Some(v6_of(2)));
    assert_eq!(ws[1].v4.map(SocketAddr::V4), Some(v4_of(2)));
    assert!(q.take(10).is_empty() && q.queued() == 0, "not emptied");
    q.enqueue(&ann(h, 1, true, Event::Completed), now);
    q.enqueue(&ann(h, 1, true, Event::Stopped), now);
    let ws = q.take(1);
    assert!(
        ws.len() == 1 && !ws[0].completed && ws[0].stopped,
        "a stop after a completion: {ws:?}"
    );
}

/// fit's `TestRequeue`: writes a failed round trip took go back, unless a later announce took
/// their place (keeping their completion), they expired, or the queue is full.
#[test]
fn requeue() {
    let mut cfg = fast_config();
    cfg.queue = 2;
    cfg.bounds.ttl = Duration::from_secs(60);
    let s = bare(cfg);
    let q = &s.inner;
    let h = hash_of("requeue");
    let now = Instant::now() + Duration::from_secs(300);
    q.enqueue(&ann(h, 1, true, Event::Completed), now);
    q.enqueue(
        &ann(h, 2, false, Event::Started),
        now - Duration::from_secs(120),
    );
    let ws = q.take(2);
    q.enqueue(&ann(h, 1, true, Event::None), now);
    q.requeue(ws, now);
    assert_eq!((q.queued(), q.dropped.load(Ordering::Relaxed)), (1, 1));
    let ws = q.take(2);
    assert!(
        ws.len() == 1 && ws[0].completed,
        "the later write lost the completion: {ws:?}"
    );
    // A full queue drops what comes back.
    q.enqueue(&ann(h, 3, false, Event::Started), now);
    let ws = q.take(1);
    q.enqueue(&ann(h, 4, false, Event::Started), now);
    q.enqueue(&ann(h, 5, false, Event::Started), now);
    q.requeue(ws, now);
    assert_eq!((q.queued(), q.dropped.load(Ordering::Relaxed)), (2, 2));
}

/// fit's `TestCache`: scrapes fill three quarters of the cache, announces all of it; torrents
/// unused for the TTL leave it, and `due` returns those whose sample is missing or old, at most
/// `max`.
#[test]
fn cache() {
    let mut cfg = fast_config();
    cfg.cache_torrents = 4;
    cfg.refresh = Duration::from_secs(1);
    cfg.bounds.ttl = Duration::from_secs(60);
    let s = bare(cfg);
    let c = &s.inner;
    let now = Instant::now();
    for i in 0..3u8 {
        let h = hash_of(&format!("scraped {}", char::from(b'a' + i)));
        assert!(
            c.entry(&h, false, now).is_some(),
            "scrape {i} found no room"
        );
    }
    assert!(
        c.entry(&hash_of("scraped d"), false, now).is_none(),
        "scrapes filled more than three quarters"
    );
    assert!(
        c.entry(&hash_of("scraped a"), false, now).is_some(),
        "a torrent already cached was refused"
    );
    assert!(c.entry(&hash_of("announced"), true, now).is_some());
    assert!(
        c.entry(&hash_of("announced 2"), true, now).is_none(),
        "announces filled the cache past its bound"
    );
    assert_eq!(c.entries.load(Ordering::Relaxed), 4);
    // A sample read now is not due; the others are, two at most.
    let e = c.lookup(&hash_of("announced")).unwrap();
    *e.snap.write().unwrap() = Some(Arc::new(Snapshot {
        at: now,
        counts: Counts::default(),
        lists: [Vec::new(), Vec::new()],
    }));
    assert_eq!(c.due(now, 2).len(), 2);
    let due = c.due(now, 10);
    assert!(
        due.len() == 3 && !due.contains(&hash_of("announced")),
        "{due:?}"
    );
    assert_eq!(c.due(now + Duration::from_secs(1), 10).len(), 4);
    // Unused for the TTL, they leave.
    c.entry(&hash_of("announced"), true, now + Duration::from_secs(60));
    let due = c.due(now + Duration::from_secs(61), 10);
    assert_eq!((due.len(), c.entries.load(Ordering::Relaxed)), (1, 1));
}

fn response(peers: &[SocketAddr], seeders: u32, leechers: u32) -> AnnounceResponse {
    let mut r = AnnounceResponse::default();
    r.peers = peers.to_vec();
    r.seeders = Some(seeders);
    r.leechers = Some(leechers);
    r
}

fn rand_below(n: usize) -> usize {
    super::rand_below(n)
}

/// fit's `TestMerge`: the sample's peers first, never the peer itself nor an expired one, a
/// seeder getting leechers only; then the instance's own that the sample lacks, up to numwant;
/// the larger counts.
#[test]
fn merging() {
    let now = Instant::now();
    let rp = |i: usize, live: bool| RemotePeer {
        id: peer_id(i),
        v4: match v4_of(i) {
            SocketAddr::V4(v) => Some(v),
            SocketAddr::V6(_) => None,
        },
        v6: None,
        expires: if live {
            now + Duration::from_secs(60)
        } else {
            now - Duration::from_secs(1)
        },
    };
    let sn = Snapshot {
        at: now,
        counts: Counts {
            complete: 2,
            incomplete: 3,
            downloaded: 1,
        },
        lists: [
            vec![rp(1, true), rp(2, true), rp(3, false)], // leechers, 3 expired
            vec![rp(4, true), rp(5, true)],
        ],
    };
    let local = response(&[v4_of(2), v4_of(6)], 1, 4);
    let mut a = ann([0; 20], 1, false, Event::None);
    let r = merge(local.clone(), &sn, &a, now, &mut rand_below);
    assert_eq!(ids(&r.peers), [2, 4, 5, 6]);
    assert_eq!(r.peers.len(), 4);
    assert_eq!((r.seeders, r.leechers), (Some(2), Some(4)));
    a.seeder = true;
    let r = merge(response(&[], 0, 0), &sn, &a, now, &mut rand_below);
    assert_eq!(ids(&r.peers), [2], "a seeder");
    (a.seeder, a.want) = (false, 2);
    assert_eq!(
        merge(local.clone(), &sn, &a, now, &mut rand_below)
            .peers
            .len(),
        2
    );
    a.want = 0;
    let r = merge(local.clone(), &sn, &a, now, &mut rand_below);
    assert!(
        r.peers.len() == 2 && r.peers[1] == v4_of(6),
        "numwant 0 keeps akio's answer"
    );
    (a.want, a.want_v4) = (10, false);
    let r = merge(local, &sn, &a, now, &mut rand_below);
    assert_eq!(r.peers.len(), 2, "no family wanted keeps akio's answer");
}

/// fit's `TestStale`: a sample older than three refreshes is not used while the shared storage
/// cannot be read; a listing falls back to the instance's own torrents then.
#[test]
fn stale() {
    let f = Arc::new(FakeShared::default());
    let (a, b) = (open_fake(&f, fast_config()), open_fake(&f, fast_config()));
    let h = hash_of("stale");
    a.must(&ann(h, 1, true, Event::Started));
    wait_written(&a, 1);
    wait_until(&b, "b to hand out a's peer", || {
        b.must(&ann(h, 2, false, Event::None)).peers.len() == 1
    });
    f.set_down(true);
    wait_until(&b, "b to stop using its old sample", || {
        b.must(&ann(h, 2, false, Event::None)).peers.is_empty()
    });
    let mut listed = Vec::new();
    b.range(&mut |h, _| {
        listed.push(h);
        true
    });
    assert_eq!(listed, [h], "a listing while down");
    // A stop of a torrent with no entry is answered too.
    b.must(&ann(hash_of("never seen"), 3, false, Event::Stopped));
    f.set_down(false);
}

/// fit's `TestFailed`: writes the storage answers with an error are counted, and the store
/// stays reachable.
#[test]
fn failed() {
    let f = Arc::new(FakeShared::default());
    f.failing.store(true, Ordering::SeqCst);
    let s = open_fake(&f, fast_config());
    s.must(&ann(hash_of("failed"), 1, false, Event::Started));
    wait_written(&s, 1);
    let st = s.status();
    assert!(
        st.failed == 1 && st.written == 0 && st.kind == "fake" && s.store.kind() == "fake",
        "{st:?}"
    );
    wait_until(&s, "reachable", || s.status().reachable);
    s.store.close();
    s.store.close();
}

/// fit's `TestManyWrites`: more announces than a cycle writes are all written.
#[test]
fn many_writes() {
    let f = Arc::new(FakeShared::default());
    let mut cfg = fast_config();
    cfg.refresh = Duration::from_secs(3600);
    cfg.timeout = Duration::from_secs(1);
    let s = open_fake(&f, cfg);
    f.set_down(true);
    let n = WRITE_BATCH * WRITE_ROUNDS + 100;
    let h = hash_of("many");
    for i in 0..n {
        s.must(&ann(h, i, false, Event::Started));
    }
    f.set_down(false);
    wait_written(&s, n as u64);
    assert_eq!(f.state.lock().unwrap().peers, n);
}

/// fit's `TestStoreEdges`: an announce the instance's own store refuses is refused and not
/// queued, a scrape with the cache full answers from memory, and a sample listing a peer twice
/// hands it out once.
#[test]
fn store_edges() {
    let mut cfg = fast_config();
    cfg.bounds.torrents = 1;
    cfg.cache_torrents = 4;
    let inst = Inst::new(bare(cfg.clone()), &cfg);
    let (a, b) = (hash_of("edges a"), hash_of("edges b"));
    inst.announce(&ann(a, 1, false, Event::Started)).unwrap();
    assert!(
        inst.announce(&ann(b, 2, false, Event::Started)).is_err(),
        "a torrent past max_torrents was taken"
    );
    assert_eq!(inst.store.inner.queued(), 1, "only the first is queued");

    // The cache full: a scrape makes no entry, and answers what the instance has.
    inst.store.inner.entries.store(4, Ordering::Relaxed);
    assert_eq!(inst.scrape(&b), (Counts::default(), false));
    assert!(
        inst.store.inner.lookup(&b).is_none(),
        "a scrape past the cache's room made an entry"
    );

    let now = Instant::now();
    let twice = RemotePeer {
        id: peer_id(3),
        v4: match v4_of(3) {
            SocketAddr::V4(v) => Some(v),
            SocketAddr::V6(_) => None,
        },
        v6: None,
        expires: now + Duration::from_secs(60),
    };
    let sn = Snapshot {
        at: now,
        counts: Counts::default(),
        lists: [vec![twice.clone()], vec![twice]],
    };
    let r = merge(
        response(&[], 0, 0),
        &sn,
        &ann([0; 20], 1, false, Event::None),
        now,
        &mut rand_below,
    );
    assert_eq!(r.peers, [v4_of(3)], "a peer listed twice");
}

// ---------------------------------------------------------------------------------------------
// The tests against the stand-in Redis (fit's redis_test.go)

/// fit's `TestRedis`: the cases against the stand-in Redis, with a password and a database,
/// each case under a prefix of its own.
#[test]
fn redis() {
    let r = standin::StandIn::start(Some("s3cret"));
    let dir = standin::TempDir::new("bt-store");
    let pw = dir.file("password", "s3cret\n");
    let open = |prefix: &str| {
        let r = &r;
        let pw = pw.clone();
        let prefix = prefix.to_owned();
        move |cfg: Config| -> Inst {
            let st = r.store_config(&prefix, &pw);
            Inst::new(super::open_redis(&st, cfg.clone()).unwrap(), &cfg)
        }
    };
    // Alone, before the others: it pauses the server.
    let o = open("test/unreachable/");
    unreachable(&o, &|up| r.pause(!up));
    std::thread::scope(|s| {
        for (name, case) in CASES {
            let o = open(&format!("test/{name}/"));
            std::thread::Builder::new()
                .name(format!("redis: {name}"))
                .spawn_scoped(s, move || case(&o))
                .unwrap();
        }
    });
    // Each script was loaded once by its source, then run by its SHA-1.
    let (evals, shas) = r.script_calls();
    assert!(evals > 0 && shas > evals, "EVAL {evals}, EVALSHA {shas}");
}

/// Many torrents listed through `ZSCAN`'s pages, and the scripts' keys under the prefix, as
/// fit's.
#[test]
fn redis_keys_and_pages() {
    let r = standin::StandIn::start(None);
    let st = r.store_config("p/", "");
    let cfg = fast_config();
    let a = Inst::new(super::open_redis(&st, cfg.clone()).unwrap(), &cfg);
    let n = 1300;
    for i in 0..n {
        let mut h = [0u8; 20];
        h[..8].copy_from_slice(&(i as u64).to_be_bytes());
        a.must(&ann(h, 1, true, Event::Started));
    }
    wait_written(&a, n as u64);
    let mut seen = 0;
    a.range(&mut |_, c| {
        assert_eq!(c.complete, 1);
        seen += 1;
        true
    });
    assert_eq!(seen, n);
    let keys = r.keys();
    assert!(
        keys.contains("p/torrents") && keys.contains("p/peers"),
        "{keys:?}"
    );
    let h = hex::of(&{
        let mut h = [0u8; 20];
        h[..8].copy_from_slice(&0u64.to_be_bytes());
        h
    });
    for k in ["s", "a"] {
        assert!(keys.contains(&format!("p/t/{h}/{k}")), "{keys:?}");
    }
}

mod hex {
    pub(super) fn of(b: &[u8]) -> String {
        crate::tracker::serve::hex(b)
    }
}

/// fit's `TestRedisTLSFiles`: a TLS file that does not read refuses the store; a store whose
/// server cannot be reached says so.
#[test]
fn redis_tls_files() {
    let dir = standin::TempDir::new("bt-store-tls");
    let mut st = standin::StandIn::config_of("127.0.0.1:1", "", "p/");
    st.redis.tls = true;
    st.redis.tls_files.ca_file = dir.0.join("missing.pem").display().to_string();
    assert!(
        super::open_redis(&st, fast_config()).is_err(),
        "a missing CA file"
    );
    let bad = dir.file("bad.pem", "not pem");
    st.redis.tls_files.ca_file = bad.clone();
    assert!(
        super::open_redis(&st, fast_config()).is_err(),
        "a CA file without certificates"
    );
    st.redis.tls_files.ca_file.clear();
    st.redis.tls_files.cert_file = bad.clone();
    st.redis.tls_files.key_file = bad;
    assert!(
        super::open_redis(&st, fast_config()).is_err(),
        "a bad client certificate"
    );
    st.redis.tls_files.cert_file.clear();
    st.redis.tls_files.key_file.clear();
    let mut cfg = fast_config();
    cfg.timeout = Duration::from_millis(100);
    let s = Inst::new(super::open_redis(&st, cfg.clone()).unwrap(), &cfg);
    assert_eq!(s.store.kind(), "redis");
    wait_until(&s, "the store to fail", || {
        let st = s.status();
        !st.error.is_empty() && !st.reachable
    });
}

/// fit's `TestAddrsCodec`: the packed addresses round-trip and bad ones are refused.
#[test]
fn addrs_codec() {
    use super::redis::{decode_addrs, encode_addrs};
    let v4: std::net::SocketAddrV4 = "10.1.2.3:6881".parse().unwrap();
    let v6: std::net::SocketAddrV6 = "[2001:db8::1]:51413".parse().unwrap();
    for (a, b) in [
        (Some(v4), Some(v6)),
        (Some(v4), None),
        (None, Some(v6)),
        (None, None),
    ] {
        assert_eq!(decode_addrs(&encode_addrs(a, b)), Some((a, b)));
    }
    for bad in [
        &b""[..],
        b"\x01abc",
        &[&b"\x02"[..], &[b'x'; 17]].concat(),
        b"\x04",
        &[&b"\x01"[..], &[b'x'; 7]].concat(),
    ] {
        assert_eq!(decode_addrs(bad), None, "{bad:?} decoded");
    }
}

/// fit's `TestParseSample`: replies that are not a sample are refused; a sample's peers that do
/// not read are skipped, their expiries moved to this instance's clock.
#[test]
fn parse_sample() {
    use super::redis::{encode_addrs, parse_sample};
    use akit_tls::RedisReply as R;
    let now = Instant::now();
    let ints = |n: &[i64]| n.iter().map(|x| R::Int(*x)).collect::<Vec<_>>();
    for v in [
        R::Int(0),
        R::Array(ints(&[1, 2, 3])),
        R::Array([ints(&[1, 2, 3]), vec![R::Bulk(vec![]), R::Nil, R::Nil]].concat()),
    ] {
        assert!(parse_sample(&v, now).is_none(), "{v:?} parsed");
    }
    let id = || R::Bulk(vec![b'i'; 20]);
    let addr = || R::Bulk(encode_addrs(Some("10.0.0.1:1".parse().unwrap()), None));
    let b = |s: &str| R::Bulk(s.as_bytes().to_vec());
    let list = R::Array(vec![
        id(),
        b("2000"),
        addr(),
        b("short"),
        b("2000"),
        addr(),
        id(),
        b("x"),
        addr(),
        id(),
        b("2000"),
        b("\x09"),
    ]);
    let sn = parse_sample(
        &R::Array([ints(&[1000, 1, 0, 4]), vec![list, R::Array(vec![])]].concat()),
        now,
    )
    .unwrap();
    assert!(
        sn.lists[1].len() == 1
            && sn.lists[0].is_empty()
            && sn.counts.downloaded == 4
            && sn.lists[1][0].expires.duration_since(now) == Duration::from_secs(1),
        "{sn:?}"
    );
}
