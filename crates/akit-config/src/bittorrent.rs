//! fit's BitTorrent roles of the config (I150): `bittorrent.client`, which downloads and seeds
//! torrents kept in its `data_dir`, and `bittorrent.tracker`, which answers announces and scrapes,
//! with fit's fields, defaults, bounds and checks (`config/bittorrent.go`,
//! `config/bittorrent_tracker.go`).
//!
//! The members are read as strictly as the rest of the config. What is left out is kept empty
//! (a string), zero (a number, a duration) or `None`; the methods give fit's defaults for it.
//! What fit reads and akit does not run yet is refused as not supported yet, each field by its
//! iteration (the [plan](https://github.com/lesismal/akit/blob/main/docs/dev-plan.md#bittorrent)):
//! the client's `categories`, `watch_dir`, `url_timeout` and `alt_speed` (I153, I154), its
//! `access`, connection limits and `disk_queue_bytes` (I154b, akio's A284), `publish` (I156) and
//! `rss` (I159, [`rss`](BitTorrentRss)). The tracker's `store` (I159) is [`BitTorrentTrackerStore`].

mod rss;
mod store;

pub use store::{
    BitTorrentTrackerStore, DEFAULT_BT_TRACKER_STORE_CACHE_PEERS,
    DEFAULT_BT_TRACKER_STORE_CACHE_TORRENTS, DEFAULT_BT_TRACKER_STORE_PREFIX,
    DEFAULT_BT_TRACKER_STORE_QUEUE, DEFAULT_BT_TRACKER_STORE_REFRESH,
    DEFAULT_BT_TRACKER_STORE_TIMEOUT, MAX_BT_TRACKER_STORE_CACHE_PEERS,
    MAX_BT_TRACKER_STORE_CACHE_TORRENTS, MAX_BT_TRACKER_STORE_QUEUE, MAX_BT_TRACKER_STORE_TIMEOUT,
    MIN_BT_TRACKER_STORE_REFRESH,
};

use std::time::Duration;

pub use rss::*;

use crate::decode::{Decoder, Obj};
use crate::error::join_field;
use crate::json::Node;
use crate::model::{Access, Console};
use crate::roles::{
    access_of, bool_opt, boolean, bytes, count, duration, list, role_console, text, text_at,
};

/// fit's `DefaultBTMaxConns`: the client's peer connections at once.
pub const DEFAULT_BT_MAX_CONNS: usize = 200;
/// fit's `DefaultBTMaxHalfOpen`: the dials to peers in flight at once.
pub const DEFAULT_BT_MAX_HALF_OPEN: usize = 32;
/// fit's `DefaultBTDiskQueueBytes`: the received blocks waiting for the disk.
pub const DEFAULT_BT_DISK_QUEUE_BYTES: u64 = 64 << 20;
/// fit's `DefaultBTMaxConnsPerTorrent`: a torrent's peer connections at once.
pub const DEFAULT_BT_MAX_CONNS_PER_TORRENT: usize = 50;
/// fit's `DefaultBTUploadSlots`: the peers a torrent uploads to at once, beside one optimistic
/// unchoke.
pub const DEFAULT_BT_UPLOAD_SLOTS: usize = 4;
/// fit's `DefaultBTMaxTorrents`: the torrents the client holds.
pub const DEFAULT_BT_MAX_TORRENTS: usize = 1000;
/// fit's `MaxBTTorrents`: the most `max_torrents` may be, and the most torrents a state file
/// may list.
pub const MAX_BT_TORRENTS: usize = 100_000;
/// fit's `MaxBTDiskWorkers`: the most `disk_workers` may be.
pub const MAX_BT_DISK_WORKERS: usize = 64;
/// fit's `DefaultBTSaveInterval`: how often, at most, the client's state is saved.
pub const DEFAULT_BT_SAVE_INTERVAL: Duration = Duration::from_secs(5);
/// fit's `DefaultBTWatchInterval`: how often `watch_dir` is looked at.
pub const DEFAULT_BT_WATCH_INTERVAL: Duration = Duration::from_secs(10);
/// fit's `DefaultBTWatchMaxFiles`: the files of `watch_dir` taken in one look.
pub const DEFAULT_BT_WATCH_MAX_FILES: usize = 100;
/// fit's `MaxBTWatchMaxFiles`: the most `watch_max_files` may be.
pub const MAX_BT_WATCH_MAX_FILES: usize = 10_000;
/// fit's `DefaultBTURLTimeout`: how long the download of a .torrent file by URL may take.
pub const DEFAULT_BT_URL_TIMEOUT: Duration = Duration::from_secs(30);
/// fit's `DefaultBTMinFreeBytes`: the disk space a download leaves free.
pub const DEFAULT_BT_MIN_FREE_BYTES: u64 = 1 << 30;
/// fit's `MaxBTCategories`: the most categories.
pub const MAX_BT_CATEGORIES: usize = 1000;
/// fit's `MaxBTSchedules`: the most `alt_speed` schedules.
pub const MAX_BT_SCHEDULES: usize = 100;
/// fit's `MaxBTPublish`: the most publish entries.
pub const MAX_BT_PUBLISH: usize = 64;
/// fit's `DefaultBTPublishMaxFiles` and `MaxBTPublishFiles`.
pub const DEFAULT_BT_PUBLISH_MAX_FILES: usize = 1000;
/// The most `max_files` may be.
pub const MAX_BT_PUBLISH_FILES: usize = 100_000;
/// fit's `DefaultBTPublishMaxTotalBytes`: 1 TiB.
pub const DEFAULT_BT_PUBLISH_MAX_TOTAL_BYTES: u64 = 1 << 40;
/// fit's `DefaultBTPublishMaxHashing` and `MaxBTPublishHashing`.
pub const DEFAULT_BT_PUBLISH_MAX_HASHING: usize = 1;
/// The most `max_hashing` may be.
pub const MAX_BT_PUBLISH_HASHING: usize = 16;
/// fit's `DefaultBTPublishCheckInterval`.
pub const DEFAULT_BT_PUBLISH_CHECK_INTERVAL: Duration = Duration::from_secs(10);

/// fit's `DefaultBTTrackerInterval`: how often clients are told to announce.
pub const DEFAULT_BT_TRACKER_INTERVAL: Duration = Duration::from_secs(30 * 60);
/// fit's `DefaultBTTrackerPeerTTL`: how long a peer is kept after its last announce.
pub const DEFAULT_BT_TRACKER_PEER_TTL: Duration = Duration::from_secs(60 * 60);
/// fit's `DefaultBTTrackerMaxTorrents`: the torrents tracked at once.
pub const DEFAULT_BT_TRACKER_MAX_TORRENTS: usize = 100_000;
/// fit's `DefaultBTTrackerMaxPeersPerTorrent`: the peers kept of one torrent.
pub const DEFAULT_BT_TRACKER_MAX_PEERS_PER_TORRENT: usize = 10_000;
/// fit's `DefaultBTTrackerMaxNumWant`: the most peers an announce gets.
pub const DEFAULT_BT_TRACKER_MAX_NUMWANT: usize = 200;
/// fit's `DefaultBTTrackerMaxScrape`: the most torrents an HTTP scrape may name.
pub const DEFAULT_BT_TRACKER_MAX_SCRAPE: usize = 64;
/// fit's `DefaultBTTrackerMaxPeers`: the peers kept of every torrent together.
pub const DEFAULT_BT_TRACKER_MAX_PEERS: usize = 500_000;
/// fit's `MaxBTTrackerPeers`: the most `max_peers` may be.
pub const MAX_BT_TRACKER_PEERS: usize = 1 << 22;
/// fit's `MaxBTTrackerTorrents`: the most `max_torrents` may be.
pub const MAX_BT_TRACKER_TORRENTS: usize = 1 << 20;
/// fit's `MaxBTTrackerPeersPerTorrent`: the most `max_peers_per_torrent` may be.
pub const MAX_BT_TRACKER_PEERS_PER_TORRENT: usize = 1 << 16;
/// fit's `MaxBTTrackerNumWant`: the most `max_numwant` may be.
pub const MAX_BT_TRACKER_NUMWANT: usize = 1000;
/// fit's `MaxBTTrackerScrape`: the most `max_scrape` may be.
pub const MAX_BT_TRACKER_SCRAPE: usize = 1000;
/// fit's `MaxBTTrackerAllow`: the most info hashes the allow-list may hold, inline and from its
/// files together.
pub const MAX_BT_TRACKER_ALLOW: usize = 1 << 20;

/// How the client's peer connections use Message Stream Encryption (`encryption`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BtEncryption {
    /// `allow`: dial in plaintext first, accept both.
    Allow,
    /// `prefer`: dial encrypted, and again in plaintext when a peer refuses; accept both.
    #[default]
    Prefer,
    /// `require`: dial and accept only encrypted connections.
    Require,
}

impl BtEncryption {
    /// The policy's name, as the config writes it.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            BtEncryption::Allow => "allow",
            BtEncryption::Prefer => "prefer",
            BtEncryption::Require => "require",
        }
    }
}

/// `bittorrent`: fit's BitTorrent roles.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BitTorrent {
    /// `client`: the BitTorrent client; none when left out.
    pub client: Option<BitTorrentClient>,
    /// `tracker`: the BitTorrent tracker; none when left out.
    pub tracker: Option<BitTorrentTracker>,
}

/// `bittorrent.client`: a client that downloads and seeds torrents kept in `data_dir`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BitTorrentClient {
    /// `listen`: the host and port peers reach the client at, TCP and UDP (uTP, the DHT and UDP
    /// trackers); port 0 picks one free for both. Required.
    pub listen: String,
    /// `data_dir`: where the client's state is kept. Required.
    pub data_dir: String,
    /// `download_dir`: where torrents added from now on download into; `<data_dir>/downloads`
    /// when left out ([`BitTorrentClient::downloads`]).
    pub download_dir: String,
    /// `encryption`: `prefer` when left out.
    pub encryption: BtEncryption,
    /// `dht`: on when left out ([`BitTorrentClient::dht_on`]).
    pub dht: Option<bool>,
    /// `pex`: on when left out ([`BitTorrentClient::pex_on`]).
    pub pex: Option<bool>,
    /// `utp`: on when left out ([`BitTorrentClient::utp_on`]).
    pub utp: Option<bool>,
    /// `lsd`: off by default.
    pub lsd: bool,
    /// `disk_workers`: the threads that read, write and hash; 0, the number of CPUs at most 8
    /// ([`BitTorrentClient::disk_threads`]).
    pub disk_workers: usize,
    /// `save_interval`: how often, at most, the state is saved; [`DEFAULT_BT_SAVE_INTERVAL`] when
    /// left out or 0.
    pub save_interval: Duration,
    /// `limits`: the client's rates and limits; the defaults when left out.
    pub limits: Option<BitTorrentLimits>,
    /// `console`: the client's pages; none when left out.
    pub console: Option<Console>,
    /// `categories` (I153): the categories a torrent may be added in.
    pub categories: Vec<BitTorrentCategory>,
    /// `watch_dir` (I153): a directory looked at for .torrent and .magnet files; none when left
    /// out.
    pub watch_dir: String,
    /// `watch_interval`: [`DEFAULT_BT_WATCH_INTERVAL`] when left out or 0.
    pub watch_interval: Duration,
    /// `watch_max_files`: [`DEFAULT_BT_WATCH_MAX_FILES`] when left out or 0.
    pub watch_max_files: usize,
    /// `url_timeout`: [`DEFAULT_BT_URL_TIMEOUT`] when left out or 0.
    pub url_timeout: Duration,
    /// `alt_speed` (I154): the alternative rates; none when left out.
    pub alt_speed: Option<BitTorrentAltSpeed>,
    /// `publish` (I156): directories published as torrents.
    pub publish: Vec<BitTorrentPublish>,
    /// `access` (I154b): the peer addresses talked to, before the global access.
    pub access: Option<Access>,
    /// `disk_queue_bytes` (I154b): [`DEFAULT_BT_DISK_QUEUE_BYTES`] when left out or 0.
    pub disk_queue_bytes: u64,
    /// `rss` (I159): the RSS auto-download; none when left out.
    pub rss: Option<BitTorrentRss>,
}

/// `bittorrent.client.publish[]` (I156): a directory published as torrents.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BitTorrentPublish {
    /// `name`: letters, digits, `_`, `.` and `-`. Required.
    pub name: String,
    /// `dir`: the directory published. Required.
    pub dir: String,
    /// `mode`: `whole_dir` when true, `per_file` (the default) when false.
    pub whole_dir: bool,
    /// `web_seed`: the http or https URL `dir` is served at; none when left out.
    pub web_seed: String,
    /// `announce`: tracker URLs, each a tier of its own.
    pub announce: Vec<String>,
    /// `private`: the torrents private (BEP 27).
    pub private: bool,
    /// `piece_length`: a power of two from 16 KiB to 64 MiB; 0 picks one by size.
    pub piece_length: u64,
    /// `files`: the files published, by pattern; every file when empty.
    pub files: Vec<String>,
    /// `exclude`: files and directories left out, by pattern.
    pub exclude: Vec<String>,
    /// `check_interval`: [`DEFAULT_BT_PUBLISH_CHECK_INTERVAL`] when left out or 0.
    pub check_interval: Duration,
    /// `max_files`: [`DEFAULT_BT_PUBLISH_MAX_FILES`] when left out or 0.
    pub max_files: usize,
    /// `max_total_bytes`: [`DEFAULT_BT_PUBLISH_MAX_TOTAL_BYTES`] when left out or 0.
    pub max_total_bytes: u64,
    /// `max_hashing`: [`DEFAULT_BT_PUBLISH_MAX_HASHING`] when left out or 0.
    pub max_hashing: usize,
}

impl BitTorrentPublish {
    /// `check_interval`, or its default.
    #[must_use]
    pub fn interval(&self) -> Duration {
        dur_or(self.check_interval, DEFAULT_BT_PUBLISH_CHECK_INTERVAL)
    }

    /// `max_files`, or its default.
    #[must_use]
    pub fn files_max(&self) -> usize {
        or(self.max_files, DEFAULT_BT_PUBLISH_MAX_FILES)
    }

    /// `max_total_bytes`, or its default.
    #[must_use]
    pub fn total_bytes(&self) -> u64 {
        if self.max_total_bytes == 0 {
            DEFAULT_BT_PUBLISH_MAX_TOTAL_BYTES
        } else {
            self.max_total_bytes
        }
    }

    /// `max_hashing`, or its default.
    #[must_use]
    pub fn hashing(&self) -> usize {
        or(self.max_hashing, DEFAULT_BT_PUBLISH_MAX_HASHING)
    }
}

/// Whether `p` is a path pattern fit's `ValidMediaPathPattern` takes: names and `*`, `?` and
/// `[...]` as Go's `path.Match` takes them, and `**` for any run of directories, split at `/`,
/// not starting with one.
#[must_use]
pub fn valid_path_pattern(p: &str) -> bool {
    !p.is_empty()
        && !p.starts_with('/')
        && p.split('/')
            .all(|seg| !seg.is_empty() && (seg == "**" || glob_segment(seg, "").is_some()))
}

/// Whether `pat` matches `path` (a path under the directory, `/`-separated): a pattern
/// without `/` matches the path's last name, one with `/` the whole path, `**` any run of
/// directories (none included).
#[must_use]
pub fn path_pattern_matches(pat: &str, path: &str) -> bool {
    if !pat.contains('/') {
        let name = path.rsplit('/').next().unwrap_or(path);
        return glob_segment(pat, name) == Some(true);
    }
    let p: Vec<&str> = pat.split('/').collect();
    let s: Vec<&str> = path.split('/').collect();
    match_segments(&p, &s)
}

fn match_segments(p: &[&str], s: &[&str]) -> bool {
    match p.split_first() {
        None => s.is_empty(),
        Some((&"**", rest)) => {
            (0..=s.len()).any(|i| match_segments(rest, s.get(i..).unwrap_or(&[])))
        }
        Some((first, rest)) => match s.split_first() {
            Some((name, srest)) => {
                glob_segment(first, name) == Some(true) && match_segments(rest, srest)
            }
            None => false,
        },
    }
}

/// Go's `path.Match` on one name: `Some(matches)`, `None` for a malformed pattern.
fn glob_segment(pat: &str, name: &str) -> Option<bool> {
    let p: Vec<char> = pat.chars().collect();
    let n: Vec<char> = name.chars().collect();
    // Checks the pattern's syntax first, as Go reports ErrBadPattern whatever the name.
    let mut i = 0usize;
    while let Some(&c) = p.get(i) {
        match c {
            '[' => {
                let mut j = i.saturating_add(1);
                if p.get(j) == Some(&'^') {
                    j = j.saturating_add(1);
                }
                let mut any = false;
                loop {
                    match p.get(j)? {
                        ']' if any => break,
                        '\\' => j = j.saturating_add(1),
                        _ => {}
                    }
                    any = true;
                    j = j.saturating_add(1);
                }
                i = j.saturating_add(1);
            }
            '\\' => {
                p.get(i.saturating_add(1))?;
                i = i.saturating_add(2);
            }
            _ => i = i.saturating_add(1),
        }
    }
    Some(glob(&p, &n))
}

fn glob(p: &[char], n: &[char]) -> bool {
    match p.split_first() {
        None => n.is_empty(),
        Some(('*', rest)) => (0..=n.len())
            .take_while(|i| n.get(..*i).is_some_and(|h| !h.contains(&'/')))
            .any(|i| glob(rest, n.get(i..).unwrap_or(&[]))),
        Some(('?', rest)) => n.split_first().is_some_and(|(_, nr)| glob(rest, nr)),
        Some(('[', _)) => {
            let Some((&c, nr)) = n.split_first() else {
                return false;
            };
            let mut j = 1usize;
            let neg = p.get(1) == Some(&'^');
            if neg {
                j = 2;
            }
            let mut hit = false;
            let mut first = true;
            while let Some(&x) = p.get(j) {
                if x == ']' && !first {
                    break;
                }
                first = false;
                let (lo, step) = if x == '\\' {
                    (p.get(j.saturating_add(1)).copied().unwrap_or(x), 2)
                } else {
                    (x, 1)
                };
                j = j.saturating_add(step);
                let mut hi = lo;
                if p.get(j) == Some(&'-') && p.get(j.saturating_add(1)).is_some_and(|y| *y != ']') {
                    hi = p.get(j.saturating_add(1)).copied().unwrap_or(lo);
                    j = j.saturating_add(2);
                }
                if lo <= c && c <= hi {
                    hit = true;
                }
            }
            hit != neg && glob(p.get(j.saturating_add(1)..).unwrap_or(&[]), nr)
        }
        Some(('\\', rest)) => match (rest.split_first(), n.split_first()) {
            (Some((pc, pr)), Some((nc, nrr))) => pc == nc && glob(pr, nrr),
            _ => false,
        },
        Some((c, rest)) => n
            .split_first()
            .is_some_and(|(nc, nr)| nc == c && glob(rest, nr)),
    }
}

/// A torrent's own limits, or a category's (I154, I154b): fit's `BitTorrentTorrentLimits`. Zero
/// takes the client's; a negative rate or seed ratio is no limit for the torrent.
#[derive(Debug, Clone, Default)]
pub struct BitTorrentTorrentLimits {
    /// `upload_rate`: bytes a second, under the client's.
    pub upload_rate: i64,
    /// `download_rate`: bytes a second, under the client's.
    pub download_rate: i64,
    /// `max_conns` (I154b): the torrent's peer connections, in place of `max_conns_per_torrent`;
    /// negative, the client's `max_conns` alone.
    pub max_conns: i64,
    /// `upload_slots` (I154b): in place of the client's; negative unchokes every interested peer.
    pub upload_slots: i64,
    /// `seed_ratio`: in place of the client's; negative seeds for ever.
    pub seed_ratio: f64,
    /// `seed_time`: in place of the client's.
    pub seed_time: Duration,
}

impl PartialEq for BitTorrentTorrentLimits {
    fn eq(&self, o: &Self) -> bool {
        self.upload_rate == o.upload_rate
            && self.download_rate == o.download_rate
            && self.max_conns == o.max_conns
            && self.upload_slots == o.upload_slots
            && self.seed_ratio.to_bits() == o.seed_ratio.to_bits()
            && self.seed_time == o.seed_time
    }
}

impl Eq for BitTorrentTorrentLimits {}

impl BitTorrentTorrentLimits {
    /// `self` with the limits `o` sets in place of its own, field by field: what a torrent's
    /// own limits `o` make of its category's `self` (fit's `Over`).
    #[must_use]
    pub fn over(&self, o: &BitTorrentTorrentLimits) -> BitTorrentTorrentLimits {
        let mut l = self.clone();
        if o.upload_rate != 0 {
            l.upload_rate = o.upload_rate;
        }
        if o.download_rate != 0 {
            l.download_rate = o.download_rate;
        }
        if o.max_conns != 0 {
            l.max_conns = o.max_conns;
        }
        if o.upload_slots != 0 {
            l.upload_slots = o.upload_slots;
        }
        if o.seed_ratio != 0.0 {
            l.seed_ratio = o.seed_ratio;
        }
        if !o.seed_time.is_zero() {
            l.seed_time = o.seed_time;
        }
        l
    }

    /// Whether it sets no limit.
    #[must_use]
    pub fn is_zero(&self) -> bool {
        *self == BitTorrentTorrentLimits::default()
    }
}

/// `bittorrent.client.alt_speed` (I154): the alternative rates.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BitTorrentAltSpeed {
    /// `upload_rate`: bytes a second while they hold; 0, unlimited.
    pub upload_rate: u64,
    /// `download_rate`: bytes a second while they hold; 0, unlimited.
    pub download_rate: u64,
    /// `schedules`: when they hold; only while the API turns them on when none.
    pub schedules: Vec<BitTorrentSchedule>,
    /// `time_zone`: `local` (the default), `utc` or an IANA name, checked when the role applies.
    pub time_zone: String,
}

/// A weekly time range of `alt_speed`, read: the days it begins on, by weekday from Sunday (0),
/// and its times as minutes from midnight, `to` 1,440 for `24:00` or `00:00`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BitTorrentSchedule {
    /// The days it begins on, Sunday first.
    pub days: [bool; 7],
    /// `from`, in minutes.
    pub from: u32,
    /// `to`, in minutes.
    pub to: u32,
}

impl BitTorrentSchedule {
    /// Whether the range holds at `minute` of a day whose weekday is `day` (Sunday 0): one whose
    /// `to` is earlier than its `from` runs into the next day.
    #[must_use]
    pub fn holds(&self, day: usize, minute: u32) -> bool {
        let on = |d: usize| self.days.get(d % 7).copied().unwrap_or(false);
        if self.from < self.to {
            on(day) && self.from <= minute && minute < self.to
        } else {
            (on(day) && minute >= self.from) || (on(day.wrapping_add(6)) && minute < self.to)
        }
    }
}

/// `HH:MM` in minutes, as fit's `parseClock`: `24:00` only for an end.
fn parse_clock(s: &str, end: bool) -> Option<u32> {
    let (h, m) = s.trim().split_once(':')?;
    if h.is_empty() || h.len() > 2 || m.len() != 2 {
        return None;
    }
    let hh: u32 = h.parse().ok()?;
    let mm: u32 = m.parse().ok()?;
    if mm > 59 || hh > 24 || (hh == 24 && (mm != 0 || !end)) {
        return None;
    }
    hh.checked_mul(60)?.checked_add(mm)
}

/// `bittorrent.client.categories[]` (I153): a category of torrents.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BitTorrentCategory {
    /// `name`: letters, digits, `_`, `.` and `-`. Required.
    pub name: String,
    /// `dir`: where its torrents download into, a relative one below `download_dir`;
    /// `<download_dir>/<name>` when left out.
    pub dir: String,
    /// `limits` (I154): each of its torrents' limits; the client's alone when left out.
    pub limits: BitTorrentTorrentLimits,
    /// `media_library`: a `media_library` to scan again when a torrent of this category completes.
    pub media_library: String,
}

impl BitTorrentClient {
    /// The category named `name`.
    #[must_use]
    pub fn category(&self, name: &str) -> Option<&BitTorrentCategory> {
        self.categories.iter().find(|c| c.name == name)
    }

    /// The directory the torrents of `c` download into, fit's `CategoryDir`.
    #[must_use]
    pub fn category_dir(&self, c: &BitTorrentCategory) -> std::path::PathBuf {
        let d = c.dir.trim();
        if d.is_empty() {
            self.downloads().join(&c.name)
        } else if std::path::Path::new(d).is_absolute() {
            std::path::PathBuf::from(d)
        } else {
            self.downloads().join(d)
        }
    }

    /// `watch_interval`, or its default.
    #[must_use]
    pub fn watch(&self) -> Duration {
        dur_or(self.watch_interval, DEFAULT_BT_WATCH_INTERVAL)
    }

    /// `watch_max_files`, or its default.
    #[must_use]
    pub fn watch_files(&self) -> usize {
        or(self.watch_max_files, DEFAULT_BT_WATCH_MAX_FILES)
    }

    /// `url_timeout`, or its default.
    #[must_use]
    pub fn url_fetch_timeout(&self) -> Duration {
        dur_or(self.url_timeout, DEFAULT_BT_URL_TIMEOUT)
    }

    /// `download_dir`, or `<data_dir>/downloads`.
    #[must_use]
    pub fn downloads(&self) -> std::path::PathBuf {
        if self.download_dir.trim().is_empty() {
            std::path::Path::new(&self.data_dir).join("downloads")
        } else {
            std::path::PathBuf::from(&self.download_dir)
        }
    }

    /// Whether the DHT is on, as it is when left out.
    #[must_use]
    pub fn dht_on(&self) -> bool {
        self.dht.unwrap_or(true)
    }

    /// Whether peer exchange is on, as it is when left out.
    #[must_use]
    pub fn pex_on(&self) -> bool {
        self.pex.unwrap_or(true)
    }

    /// Whether uTP is on, as it is when left out.
    #[must_use]
    pub fn utp_on(&self) -> bool {
        self.utp.unwrap_or(true)
    }

    /// `save_interval`, or its default.
    #[must_use]
    pub fn save(&self) -> Duration {
        if self.save_interval.is_zero() {
            DEFAULT_BT_SAVE_INTERVAL
        } else {
            self.save_interval
        }
    }

    /// `disk_workers`, or the number of CPUs, at most 8.
    #[must_use]
    pub fn disk_threads(&self) -> usize {
        if self.disk_workers > 0 {
            return self.disk_workers;
        }
        std::thread::available_parallelism().map_or(1, |n| n.get().min(8))
    }

    /// `disk_queue_bytes`, or its default.
    #[must_use]
    pub fn disk_queue(&self) -> u64 {
        if self.disk_queue_bytes == 0 {
            DEFAULT_BT_DISK_QUEUE_BYTES
        } else {
            self.disk_queue_bytes
        }
    }

    /// The access's list files, which the role watches.
    #[must_use]
    pub fn access_files(&self) -> Vec<String> {
        self.access
            .as_ref()
            .map(|a| {
                a.allow_files
                    .iter()
                    .chain(a.deny_files.iter())
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// `limits`, or the defaults.
    #[must_use]
    pub fn limits_or_default(&self) -> BitTorrentLimits {
        self.limits.clone().unwrap_or_default()
    }

    /// `limits.max_torrents`, or its default.
    #[must_use]
    pub fn torrents(&self) -> usize {
        self.limits_or_default().torrents()
    }
}

/// `bittorrent.client.limits`: the client's rates and limits.
#[derive(Debug, Clone, Default)]
pub struct BitTorrentLimits {
    /// `upload_rate`: bytes a second uploaded, all torrents together; 0, unlimited.
    pub upload_rate: u64,
    /// `download_rate`: bytes a second downloaded, all torrents together; 0, unlimited.
    pub download_rate: u64,
    /// `max_conns` (I154b): [`DEFAULT_BT_MAX_CONNS`] when left out or 0.
    pub max_conns: usize,
    /// `max_conns_per_torrent`: [`DEFAULT_BT_MAX_CONNS_PER_TORRENT`] when left out or 0.
    pub max_conns_per_torrent: usize,
    /// `max_half_open` (I154b): [`DEFAULT_BT_MAX_HALF_OPEN`] when left out or 0.
    pub max_half_open: usize,
    /// `upload_slots`: [`DEFAULT_BT_UPLOAD_SLOTS`] when left out or 0.
    pub upload_slots: usize,
    /// `seed_ratio`: pause a torrent once it uploaded this many times its size; 0, never.
    pub seed_ratio: f64,
    /// `seed_time`: pause a torrent once it seeded this long; 0, never.
    pub seed_time: Duration,
    /// `max_torrents`: [`DEFAULT_BT_MAX_TORRENTS`] when left out or 0.
    pub max_torrents: usize,
    /// `max_active_downloads` (I153): the most torrents downloading at once; 0, no queue.
    pub max_active_downloads: usize,
    /// `max_active_seeds` (I153): the most torrents seeding at once; 0, no queue.
    pub max_active_seeds: usize,
    /// `min_free_bytes` (I153): [`DEFAULT_BT_MIN_FREE_BYTES`] when left out or 0.
    pub min_free_bytes: u64,
}

impl PartialEq for BitTorrentLimits {
    fn eq(&self, o: &Self) -> bool {
        self.upload_rate == o.upload_rate
            && self.download_rate == o.download_rate
            && self.max_conns == o.max_conns
            && self.max_conns_per_torrent == o.max_conns_per_torrent
            && self.max_half_open == o.max_half_open
            && self.upload_slots == o.upload_slots
            && self.seed_ratio.to_bits() == o.seed_ratio.to_bits()
            && self.seed_time == o.seed_time
            && self.max_torrents == o.max_torrents
            && self.max_active_downloads == o.max_active_downloads
            && self.max_active_seeds == o.max_active_seeds
            && self.min_free_bytes == o.min_free_bytes
    }
}

impl Eq for BitTorrentLimits {}

impl BitTorrentLimits {
    /// `max_conns`, or its default.
    #[must_use]
    pub fn conns(&self) -> usize {
        or(self.max_conns, DEFAULT_BT_MAX_CONNS)
    }

    /// `max_half_open`, or its default.
    #[must_use]
    pub fn half_open(&self) -> usize {
        or(self.max_half_open, DEFAULT_BT_MAX_HALF_OPEN)
    }

    /// `max_conns_per_torrent`, or its default.
    #[must_use]
    pub fn conns_per_torrent(&self) -> usize {
        or(self.max_conns_per_torrent, DEFAULT_BT_MAX_CONNS_PER_TORRENT)
    }

    /// `upload_slots`, or its default.
    #[must_use]
    pub fn slots(&self) -> usize {
        or(self.upload_slots, DEFAULT_BT_UPLOAD_SLOTS)
    }

    /// `max_torrents`, or its default.
    #[must_use]
    pub fn torrents(&self) -> usize {
        or(self.max_torrents, DEFAULT_BT_MAX_TORRENTS)
    }

    /// `min_free_bytes`, or its default.
    #[must_use]
    pub fn free_bytes(&self) -> u64 {
        if self.min_free_bytes == 0 {
            DEFAULT_BT_MIN_FREE_BYTES
        } else {
            self.min_free_bytes
        }
    }
}

/// `bittorrent.tracker`: a tracker over HTTP (the routes' `bt_tracker` handler) and UDP (its own
/// `listen`), its swarms in memory.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BitTorrentTracker {
    /// `listen`: where UDP announces and scrapes are answered; none when left out.
    pub listen: String,
    /// `interval`: [`DEFAULT_BT_TRACKER_INTERVAL`] when left out or 0.
    pub interval: Duration,
    /// `min_interval`: the HTTP answers' `min interval`; none when left out.
    pub min_interval: Duration,
    /// `peer_ttl`: [`DEFAULT_BT_TRACKER_PEER_TTL`] when left out or 0.
    pub peer_ttl: Duration,
    /// `max_torrents`: [`DEFAULT_BT_TRACKER_MAX_TORRENTS`] when left out or 0.
    pub max_torrents: usize,
    /// `max_peers_per_torrent`: [`DEFAULT_BT_TRACKER_MAX_PEERS_PER_TORRENT`] when left out or 0.
    pub max_peers_per_torrent: usize,
    /// `max_peers`: the peers kept of every torrent together, [`DEFAULT_BT_TRACKER_MAX_PEERS`]
    /// when left out or 0.
    pub max_peers: usize,
    /// `max_numwant`: [`DEFAULT_BT_TRACKER_MAX_NUMWANT`] when left out or 0.
    pub max_numwant: usize,
    /// `max_scrape`: [`DEFAULT_BT_TRACKER_MAX_SCRAPE`] when left out or 0.
    pub max_scrape: usize,
    /// `allow`: the info hashes tracked, in hex (40 or 64 digits).
    pub allow: Vec<String>,
    /// `allow_files`: files of more allowed info hashes, one a line.
    pub allow_files: Vec<String>,
    /// `access`: the client addresses served, before the global access.
    pub access: Option<Access>,
    /// `console`: the tracker's pages; none when left out.
    pub console: Option<Console>,
    /// `auth` (I159): the `media_auth` policy whose passkeys the tracker takes, which makes it
    /// private; `""` for a public tracker.
    pub auth: String,
    /// `store` (I159): the store of the swarms the trackers of several instances share; each
    /// instance's own, in memory, when left out.
    pub store: Option<BitTorrentTrackerStore>,
}

impl BitTorrentTracker {
    /// `interval`, or its default.
    #[must_use]
    pub fn interval_or(&self) -> Duration {
        dur_or(self.interval, DEFAULT_BT_TRACKER_INTERVAL)
    }

    /// `peer_ttl`, or its default.
    #[must_use]
    pub fn ttl(&self) -> Duration {
        dur_or(self.peer_ttl, DEFAULT_BT_TRACKER_PEER_TTL)
    }

    /// `max_torrents`, or its default.
    #[must_use]
    pub fn torrents(&self) -> usize {
        or(self.max_torrents, DEFAULT_BT_TRACKER_MAX_TORRENTS)
    }

    /// `max_peers_per_torrent`, or its default.
    #[must_use]
    pub fn peers_per_torrent(&self) -> usize {
        or(
            self.max_peers_per_torrent,
            DEFAULT_BT_TRACKER_MAX_PEERS_PER_TORRENT,
        )
    }

    /// `max_peers`, or its default.
    #[must_use]
    pub fn peers(&self) -> usize {
        or(self.max_peers, DEFAULT_BT_TRACKER_MAX_PEERS)
    }

    /// `max_numwant`, or its default.
    #[must_use]
    pub fn numwant(&self) -> usize {
        or(self.max_numwant, DEFAULT_BT_TRACKER_MAX_NUMWANT)
    }

    /// `max_scrape`, or its default.
    #[must_use]
    pub fn scrape(&self) -> usize {
        or(self.max_scrape, DEFAULT_BT_TRACKER_MAX_SCRAPE)
    }

    /// `allow_files` and the access's list files, which the role has watched.
    #[must_use]
    pub fn files(&self) -> Vec<String> {
        let mut out = self.allow_files.clone();
        if let Some(a) = &self.access {
            out.extend(a.allow_files.iter().cloned());
            out.extend(a.deny_files.iter().cloned());
        }
        out
    }
}

/// An info hash of a tracker's allow-list, fit's `ParseInfoHash`: 40 hex digits, a v1 hash, or
/// 64, a v2 hash cut to its first 20 bytes as trackers key it (BEP 52). Spaces around it are
/// ignored.
#[must_use]
pub fn parse_info_hash(s: &str) -> Option<[u8; 20]> {
    let s = s.trim();
    if s.len() != 40 && s.len() != 64 {
        return None;
    }
    let b = s.as_bytes();
    // A 64-digit hash is hex throughout, though only its first 20 bytes are kept.
    if !b.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let mut out = [0u8; 20];
    for (o, pair) in out.iter_mut().zip(b.chunks_exact(2)) {
        *o = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

fn or(v: usize, default: usize) -> usize {
    if v == 0 { default } else { v }
}

fn dur_or(v: Duration, default: Duration) -> Duration {
    if v.is_zero() { default } else { v }
}

/// fit's `btstream.DefaultPrefix`.
pub const DEFAULT_BT_STREAM_PREFIX: &str = "/bt/";
/// fit's `DefaultMaxStreams`: the responses streamed at once.
pub const DEFAULT_BT_STREAM_MAX_STREAMS: usize = 32;
/// The most `max_streams` may be.
pub const MAX_BT_STREAM_MAX_STREAMS: usize = 4096;
/// fit's `DefaultReadTimeout`: how long a read waits for its piece.
pub const DEFAULT_BT_STREAM_READ_TIMEOUT: Duration = Duration::from_secs(60);
/// fit's `DefaultReadahead`.
pub const DEFAULT_BT_STREAM_READAHEAD: u64 = 8 << 20;
/// The least and the most `readahead_bytes` may be.
pub const MIN_BT_STREAM_READAHEAD: u64 = 64 << 10;
/// The most `readahead_bytes` may be.
pub const MAX_BT_STREAM_READAHEAD: u64 = 256 << 20;
/// fit's `DefaultInfoTimeout`: how long a request waits for a magnet link's info.
pub const DEFAULT_BT_STREAM_INFO_TIMEOUT: Duration = Duration::from_secs(60);
/// fit's `DefaultMaxTemporary`.
pub const DEFAULT_BT_STREAM_MAX_TEMPORARY: usize = 4;
/// The most `max_temporary` may be.
pub const MAX_BT_STREAM_MAX_TEMPORARY: usize = 1000;
/// fit's `DefaultMaxTemporaryBytes`: 16 GiB.
pub const DEFAULT_BT_STREAM_MAX_TEMPORARY_BYTES: u64 = 16 << 30;
/// fit's `DefaultTemporaryTTL`.
pub const DEFAULT_BT_STREAM_TEMPORARY_TTL: Duration = Duration::from_secs(600);
/// The longest `temporary_ttl` may be: 7 days.
pub const MAX_BT_STREAM_TEMPORARY_TTL: Duration = Duration::from_secs(7 * 24 * 3600);

/// The `bt_stream` handler's params (I155, fit's `handler/btstream`): a file of a torrent of the
/// `bittorrent.client` role served with Range while it downloads.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BtStream {
    /// `prefix`: the part of the path before a torrent's info hash, ending in `/`;
    /// [`DEFAULT_BT_STREAM_PREFIX`] when left out.
    pub prefix: String,
    /// `auth`: the `media_auth` policy every request must satisfy, `play` on `bt/<info hash>`
    /// (and `publish` to add a torrent by magnet link); empty for none.
    pub auth: String,
    /// `max_streams`: [`DEFAULT_BT_STREAM_MAX_STREAMS`] when 0.
    pub max_streams: usize,
    /// `read_timeout`: [`DEFAULT_BT_STREAM_READ_TIMEOUT`] when zero.
    pub read_timeout: Duration,
    /// `readahead_bytes`: [`DEFAULT_BT_STREAM_READAHEAD`] when 0.
    pub readahead_bytes: u64,
    /// `magnet`: a request may add the torrent its path names from its `magnet` query.
    pub magnet: bool,
    /// `info_timeout`: [`DEFAULT_BT_STREAM_INFO_TIMEOUT`] when zero.
    pub info_timeout: Duration,
    /// `max_temporary`: [`DEFAULT_BT_STREAM_MAX_TEMPORARY`] when 0.
    pub max_temporary: usize,
    /// `max_temporary_bytes`: [`DEFAULT_BT_STREAM_MAX_TEMPORARY_BYTES`] when 0.
    pub max_temporary_bytes: u64,
    /// `temporary_ttl`: [`DEFAULT_BT_STREAM_TEMPORARY_TTL`] when zero.
    pub temporary_ttl: Duration,
    /// `cache_control`: sent as `Cache-Control`; none when empty.
    pub cache_control: String,
    /// `cors`: sent as `Access-Control-Allow-Origin`; none when empty.
    pub cors: String,
    /// The policy `auth` names, from the config.
    pub policy: Option<crate::media::MediaAuth>,
}

impl BtStream {
    /// `prefix`, or its default, ending in `/`.
    #[must_use]
    pub fn prefix_or(&self) -> String {
        let p = if self.prefix.is_empty() {
            DEFAULT_BT_STREAM_PREFIX
        } else {
            &self.prefix
        };
        if p.ends_with('/') {
            p.to_owned()
        } else {
            format!("{p}/")
        }
    }

    /// `max_streams`, or its default.
    #[must_use]
    pub fn streams(&self) -> usize {
        or(self.max_streams, DEFAULT_BT_STREAM_MAX_STREAMS)
    }

    /// `read_timeout`, or its default.
    #[must_use]
    pub fn read_timeout_or(&self) -> Duration {
        dur_or(self.read_timeout, DEFAULT_BT_STREAM_READ_TIMEOUT)
    }

    /// `readahead_bytes`, or its default.
    #[must_use]
    pub fn readahead(&self) -> u64 {
        if self.readahead_bytes == 0 {
            DEFAULT_BT_STREAM_READAHEAD
        } else {
            self.readahead_bytes
        }
    }

    /// `info_timeout`, or its default.
    #[must_use]
    pub fn info_timeout_or(&self) -> Duration {
        dur_or(self.info_timeout, DEFAULT_BT_STREAM_INFO_TIMEOUT)
    }

    /// `max_temporary`, or its default.
    #[must_use]
    pub fn temporaries(&self) -> usize {
        or(self.max_temporary, DEFAULT_BT_STREAM_MAX_TEMPORARY)
    }

    /// `max_temporary_bytes`, or its default.
    #[must_use]
    pub fn temporary_bytes(&self) -> u64 {
        if self.max_temporary_bytes == 0 {
            DEFAULT_BT_STREAM_MAX_TEMPORARY_BYTES
        } else {
            self.max_temporary_bytes
        }
    }

    /// `temporary_ttl`, or its default.
    #[must_use]
    pub fn ttl(&self) -> Duration {
        dur_or(self.temporary_ttl, DEFAULT_BT_STREAM_TEMPORARY_TTL)
    }
}

const BT_STREAM_FIELDS: &[&str] = &[
    "prefix",
    "auth",
    "max_streams",
    "read_timeout",
    "readahead_bytes",
    "magnet",
    "info_timeout",
    "max_temporary",
    "max_temporary_bytes",
    "temporary_ttl",
    "cache_control",
    "cors",
];

/// Decodes the `bt_stream` handler's params with fit's checks (`BTStream.Provision`); the
/// policy `auth` names is found once every file is read.
pub(crate) fn bt_stream(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    path: &str,
) -> Option<BtStream> {
    let mut h = BtStream::default();
    let Some(n) = params else {
        return Some(h);
    };
    let mut o = d.object(n, path)?;
    if let Some((p, off)) = text_at(d, &mut o, "prefix") {
        if !p.is_empty() && !p.starts_with('/') {
            d.error(off, &o.at("prefix"), format!("{p:?} does not start with /"));
        }
        h.prefix = p;
    }
    h.auth = text(d, &mut o, "auth");
    let streams_off = o.key_off("max_streams");
    h.max_streams = count(d, &mut o, "max_streams", i64::MAX);
    if h.max_streams > MAX_BT_STREAM_MAX_STREAMS {
        d.error(
            streams_off.unwrap_or(o.off),
            &o.at("max_streams"),
            format!("{} is more than {MAX_BT_STREAM_MAX_STREAMS}", h.max_streams),
        );
    }
    h.read_timeout = duration(d, &mut o, "read_timeout");
    let ra_off = o.key_off("readahead_bytes");
    h.readahead_bytes = bytes(d, &mut o, "readahead_bytes");
    let ra = h.readahead();
    if !(MIN_BT_STREAM_READAHEAD..=MAX_BT_STREAM_READAHEAD).contains(&ra) {
        d.error(
            ra_off.unwrap_or(o.off),
            &o.at("readahead_bytes"),
            format!("{ra} is not between 64 KiB and 256 MiB"),
        );
    }
    let magnet_off = o.key_off("magnet");
    h.magnet = boolean(d, &mut o, "magnet");
    if h.magnet && h.auth.is_empty() {
        d.error(
            magnet_off.unwrap_or(o.off),
            &o.at("magnet"),
            "magnet needs auth: adding a torrent downloads from the internet, so it is let only \
             to those with publish on bt/<info hash>",
        );
    }
    h.info_timeout = duration(d, &mut o, "info_timeout");
    let temp_off = o.key_off("max_temporary");
    h.max_temporary = count(d, &mut o, "max_temporary", i64::MAX);
    if h.max_temporary > MAX_BT_STREAM_MAX_TEMPORARY {
        d.error(
            temp_off.unwrap_or(o.off),
            &o.at("max_temporary"),
            format!(
                "{} is more than {MAX_BT_STREAM_MAX_TEMPORARY}",
                h.max_temporary
            ),
        );
    }
    h.max_temporary_bytes = bytes(d, &mut o, "max_temporary_bytes");
    let ttl_off = o.key_off("temporary_ttl");
    h.temporary_ttl = duration(d, &mut o, "temporary_ttl");
    if h.temporary_ttl > MAX_BT_STREAM_TEMPORARY_TTL {
        d.error(
            ttl_off.unwrap_or(o.off),
            &o.at("temporary_ttl"),
            format!(
                "{} is more than {}",
                crate::duration::format(h.temporary_ttl),
                crate::duration::format(MAX_BT_STREAM_TEMPORARY_TTL)
            ),
        );
    }
    for (key, slot) in [
        ("cache_control", &mut h.cache_control),
        ("cors", &mut h.cors),
    ] {
        if let Some((s, soff)) = text_at(d, &mut o, key) {
            if s.contains(['\r', '\n']) {
                d.error(
                    soff,
                    &o.at(key),
                    "cache_control and cors may not hold a line break",
                );
            }
            *slot = s;
        }
    }
    o.finish(d, BT_STREAM_FIELDS, &[]);
    Some(h)
}

// What akit reads, and what fit reads that akit does not yet, object by object.

const BITTORRENT_FIELDS: &[&str] = &["client", "tracker"];
const BT_CLIENT_FIELDS: &[&str] = &[
    "listen",
    "data_dir",
    "download_dir",
    "encryption",
    "dht",
    "pex",
    "utp",
    "lsd",
    "disk_workers",
    "save_interval",
    "limits",
    "console",
    // I153.
    "categories",
    "watch_dir",
    "watch_interval",
    "watch_max_files",
    "url_timeout",
    // I154.
    "alt_speed",
    // I156.
    "publish",
    // I154b.
    "access",
    "disk_queue_bytes",
    // I159.
    "rss",
];
const BT_CLIENT_FIT_ONLY: &[&str] = &[];
const BT_LIMITS_FIELDS: &[&str] = &[
    "upload_rate",
    "download_rate",
    "max_conns_per_torrent",
    "upload_slots",
    "seed_ratio",
    "seed_time",
    "max_torrents",
    // I154b.
    "max_conns",
    "max_half_open",
    // I153.
    "max_active_downloads",
    "max_active_seeds",
    "min_free_bytes",
];
const BT_LIMITS_FIT_ONLY: &[&str] = &[];
const BT_CATEGORY_FIELDS: &[&str] = &["name", "dir", "limits", "media_library"];
const BT_CATEGORY_FIT_ONLY: &[&str] = &[];
const BT_TORRENT_LIMITS_FIELDS: &[&str] = &[
    // Bytes a second, under the client's.
    "upload_rate",
    "download_rate",
    "seed_ratio",
    "seed_time",
    // I154b.
    "max_conns",
    "upload_slots",
];
const BT_TORRENT_LIMITS_FIT_ONLY: &[&str] = &[];
const BT_ALT_SPEED_FIELDS: &[&str] = &["upload_rate", "download_rate", "schedules", "time_zone"];
const BT_SCHEDULE_FIELDS: &[&str] = &["days", "from", "to"];
const BT_PUBLISH_FIELDS: &[&str] = &[
    "name",
    "dir",
    "mode",
    "web_seed",
    "announce",
    "private",
    "piece_length",
    "files",
    "exclude",
    "check_interval",
    "max_files",
    "max_total_bytes",
    "max_hashing",
];
const BT_TRACKER_FIELDS: &[&str] = &[
    "listen",
    "interval",
    "min_interval",
    "peer_ttl",
    "max_torrents",
    "max_peers_per_torrent",
    "max_peers",
    "max_numwant",
    "max_scrape",
    "allow",
    "allow_files",
    "access",
    "console",
    "auth",
    "store",
];

/// Decodes `bittorrent`, with the `media_auth` policy its tracker names (I159), checked once
/// every file is read.
pub(crate) fn bittorrent(
    d: &mut Decoder<'_>,
    n: &Node,
    path: &str,
) -> Option<(BitTorrent, Vec<crate::media::AuthRef>)> {
    let mut o = d.object(n, path)?;
    let mut refs = Vec::new();
    let client = o
        .take("client")
        .and_then(|v| client(d, v, &join_field(path, "client"), &mut refs));
    let tracker = o
        .take("tracker")
        .and_then(|v| tracker(d, v, &join_field(path, "tracker"), &mut refs));
    o.finish(d, BITTORRENT_FIELDS, &[]);
    Some((BitTorrent { client, tracker }, refs))
}

/// A listener's address: a host and port, as fit's `checkAddress`.
fn check_listen(d: &mut Decoder<'_>, o: &Obj<'_>, address: &str, off: usize) {
    if let Err(msg) = crate::model::check_address(address) {
        d.error(off, &o.at("listen"), msg);
    } else {
        d.address_at(&o.at("listen"), off);
    }
}

fn client(
    d: &mut Decoder<'_>,
    n: &Node,
    path: &str,
    refs: &mut Vec<crate::media::AuthRef>,
) -> Option<BitTorrentClient> {
    let mut o = d.object(n, path)?;
    let mut c = BitTorrentClient::default();
    if let Some(v) = o.require(d, "listen") {
        if let Some(s) = d.string(v, &o.at("listen")) {
            check_listen(d, &o, &s, v.off);
            c.listen = s;
        }
    }
    if let Some(v) = o.require(d, "data_dir") {
        if let Some(s) = d.string(v, &o.at("data_dir")) {
            if s.trim().is_empty() {
                d.error(v.off, &o.at("data_dir"), "data_dir may not be empty");
            }
            c.data_dir = s;
        }
    }
    c.download_dir = text(d, &mut o, "download_dir");
    if let Some((s, off)) = text_at(d, &mut o, "encryption") {
        c.encryption = match s.as_str() {
            "allow" => BtEncryption::Allow,
            "prefer" => BtEncryption::Prefer,
            "require" => BtEncryption::Require,
            _ => {
                d.error(
                    off,
                    &o.at("encryption"),
                    format!("{s:?} is not one of allow, prefer, require"),
                );
                BtEncryption::Prefer
            }
        };
    }
    c.dht = bool_opt(d, &mut o, "dht");
    c.pex = bool_opt(d, &mut o, "pex");
    c.utp = bool_opt(d, &mut o, "utp");
    c.lsd = boolean(d, &mut o, "lsd");
    c.disk_workers = count(d, &mut o, "disk_workers", MAX_BT_DISK_WORKERS as i64);
    c.save_interval = duration(d, &mut o, "save_interval");
    c.limits = o.take("limits").and_then(|v| limits(d, v, &o.at("limits")));
    c.console = role_console(d, &mut o);
    let cats = list(d, &mut o, "categories", category);
    if cats.len() > MAX_BT_CATEGORIES {
        d.error(
            o.key_off("categories").unwrap_or(o.off),
            &o.at("categories"),
            format!("at most {MAX_BT_CATEGORIES} categories"),
        );
    }
    for (i, (cat, off, p)) in cats.iter().enumerate() {
        if cats.iter().take(i).any(|(o, _, _)| o.name == cat.name) {
            d.error(
                *off,
                &join_field(p, "name"),
                format!("another category is already named {:?}", cat.name),
            );
        }
        if !cat.media_library.is_empty() {
            refs.push(crate::media::AuthRef {
                off: *off,
                path: join_field(p, "media_library"),
                name: cat.media_library.clone(),
                library: true,
                needs_key: false,
            });
        }
    }
    c.categories = cats.into_iter().map(|(c, _, _)| c).collect();
    c.watch_dir = text(d, &mut o, "watch_dir");
    c.watch_interval = duration(d, &mut o, "watch_interval");
    c.watch_max_files = count(d, &mut o, "watch_max_files", MAX_BT_WATCH_MAX_FILES as i64);
    c.url_timeout = duration(d, &mut o, "url_timeout");
    c.alt_speed = o
        .take("alt_speed")
        .and_then(|v| alt_speed(d, v, &o.at("alt_speed")));
    let pubs = list(d, &mut o, "publish", publish);
    if pubs.len() > MAX_BT_PUBLISH {
        d.error(
            o.key_off("publish").unwrap_or(o.off),
            &o.at("publish"),
            format!("{} publish entries, more than {MAX_BT_PUBLISH}", pubs.len()),
        );
    }
    for (i, (e, off, p)) in pubs.iter().enumerate() {
        if pubs.iter().take(i).any(|(o, _, _)| o.name == e.name) {
            d.error(
                *off,
                &join_field(p, "name"),
                format!("another publish entry is already named {:?}", e.name),
            );
        }
    }
    c.publish = pubs.into_iter().map(|(e, _, _)| e).collect();
    c.access = access_of(d, &mut o);
    c.disk_queue_bytes = bytes(d, &mut o, "disk_queue_bytes");
    let cats: Vec<String> = c.categories.iter().map(|c| c.name.clone()).collect();
    c.rss = o.take("rss").and_then(|v| rss(d, v, &o.at("rss"), &cats));
    o.finish(d, BT_CLIENT_FIELDS, BT_CLIENT_FIT_ONLY);
    Some(c)
}

fn limits(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<BitTorrentLimits> {
    let mut o = d.object(n, path)?;
    let l = BitTorrentLimits {
        upload_rate: bytes(d, &mut o, "upload_rate"),
        download_rate: bytes(d, &mut o, "download_rate"),
        max_conns: count(d, &mut o, "max_conns", i64::from(i32::MAX)),
        max_conns_per_torrent: count(d, &mut o, "max_conns_per_torrent", i64::from(i32::MAX)),
        max_half_open: count(d, &mut o, "max_half_open", i64::from(i32::MAX)),
        upload_slots: count(d, &mut o, "upload_slots", i64::from(i32::MAX)),
        seed_ratio: o
            .take("seed_ratio")
            .and_then(|v| {
                let at = o.at("seed_ratio");
                let r = d.number(v, &at)?;
                if r < 0.0 {
                    d.error(v.off, &at, format!("{r} is less than 0"));
                    return None;
                }
                Some(r)
            })
            .unwrap_or(0.0),
        seed_time: duration(d, &mut o, "seed_time"),
        max_torrents: count(d, &mut o, "max_torrents", MAX_BT_TORRENTS as i64),
        max_active_downloads: count(d, &mut o, "max_active_downloads", i64::from(i32::MAX)),
        max_active_seeds: count(d, &mut o, "max_active_seeds", i64::from(i32::MAX)),
        min_free_bytes: bytes(d, &mut o, "min_free_bytes"),
    };
    o.finish(d, BT_LIMITS_FIELDS, BT_LIMITS_FIT_ONLY);
    Some(l)
}

fn category(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<BitTorrentCategory> {
    let mut o = d.object(n, path)?;
    let mut c = BitTorrentCategory::default();
    if let Some(v) = o.require(d, "name") {
        if let Some(s) = d.string(v, &o.at("name")) {
            if !crate::model::valid_name(&s) {
                d.error(v.off, &o.at("name"), crate::model::bad_name(&s));
            }
            c.name = s;
        }
    }
    if let Some((dir, off)) = text_at(d, &mut o, "dir") {
        let t = dir.trim();
        let p = std::path::Path::new(t);
        let local = p.components().all(|c| {
            matches!(
                c,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        });
        if !t.is_empty() && !p.is_absolute() && !local {
            d.error(
                off,
                &o.at("dir"),
                format!("{dir:?} leads out of download_dir: a relative dir stays below it"),
            );
        }
        c.dir = dir;
    }
    if let Some(v) = o.take("limits") {
        if let Some(l) = torrent_limits(d, v, &o.at("limits")) {
            c.limits = l;
        }
    }
    if let Some((lib, _)) = text_at(d, &mut o, "media_library") {
        c.media_library = lib;
    }
    o.finish(d, BT_CATEGORY_FIELDS, BT_CATEGORY_FIT_ONLY);
    Some(c)
}

/// Whether `u` is an absolute URL of one of `schemes` with a host; its path, query and fragment.
fn url_parts<'u>(u: &'u str, schemes: &[&str]) -> Option<(&'u str, bool)> {
    let (scheme, rest) = u.split_once("://")?;
    if !schemes.contains(&scheme) {
        return None;
    }
    let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    if host_end == 0 {
        return None;
    }
    let tail = rest.get(host_end..).unwrap_or("");
    let path = tail.split(['?', '#']).next().unwrap_or("");
    Some((path, tail.contains(['?', '#'])))
}

fn publish(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<BitTorrentPublish> {
    let mut o = d.object(n, path)?;
    let mut e = BitTorrentPublish::default();
    if let Some(v) = o.require(d, "name") {
        if let Some(s) = d.string(v, &o.at("name")) {
            if !crate::model::valid_name(&s) {
                d.error(v.off, &o.at("name"), crate::model::bad_name(&s));
            }
            e.name = s;
        }
    }
    let mut dir_base = None;
    if let Some(v) = o.require(d, "dir") {
        if let Some(s) = d.string(v, &o.at("dir")) {
            let t = s.trim();
            if t.is_empty() {
                d.error(v.off, &o.at("dir"), "dir may not be empty");
            } else {
                let abs = std::path::absolute(t).unwrap_or_else(|_| t.into());
                if abs.parent().is_none() {
                    d.error(
                        v.off,
                        &o.at("dir"),
                        format!("{s:?} is the root of a file system, which is not published"),
                    );
                }
                dir_base = abs.file_name().map(|n| n.to_string_lossy().into_owned());
            }
            e.dir = s;
        }
    }
    if let Some((m, off)) = text_at(d, &mut o, "mode") {
        match m.as_str() {
            "" | "per_file" => {}
            "whole_dir" => e.whole_dir = true,
            _ => d.error(
                off,
                &o.at("mode"),
                format!("{m:?} is not one of per_file, whole_dir"),
            ),
        }
    }
    if let Some((w, off)) = text_at(d, &mut o, "web_seed") {
        if !w.is_empty() {
            match url_parts(&w, &["http", "https"]) {
                None => d.error(off, &o.at("web_seed"), format!("{w:?} is not an http or https URL")),
                Some((_, true)) => d.error(
                    off,
                    &o.at("web_seed"),
                    format!(
                        "{w:?} has a query or a fragment, which a web seed's URL may not: the paths of the files are appended to it"
                    ),
                ),
                Some((p, false)) => {
                    let last = p.trim_end_matches('/').rsplit('/').next().unwrap_or("");
                    if e.whole_dir && dir_base.as_deref().is_some_and(|b| b != last) {
                        d.error(
                            off,
                            &o.at("web_seed"),
                            format!(
                                "in mode whole_dir the URL's last element must be the directory's, {:?}: clients ask the URL's parent for <name>/<path>, the torrent being named as the directory",
                                dir_base.unwrap_or_default()
                            ),
                        );
                    }
                }
            }
        }
        e.web_seed = w;
    }
    e.announce = list(d, &mut o, "announce", |d, n, p| {
        let s = d.string(n, p)?;
        if url_parts(&s, &["http", "https", "udp"]).is_none() {
            d.error(
                n.off,
                p,
                format!("{s:?} is not an http, https or udp tracker URL"),
            );
        }
        Some(s)
    })
    .into_iter()
    .map(|(s, _, _)| s)
    .collect();
    e.private = boolean(d, &mut o, "private");
    if let Some(v) = o.take("piece_length") {
        if let Some(l) = d.int(v, &o.at("piece_length"), 0, 64 << 20) {
            let l = u64::try_from(l).unwrap_or(0);
            if l != 0 && (l < 16 << 10 || !l.is_power_of_two()) {
                d.error(
                    v.off,
                    &o.at("piece_length"),
                    format!("{l} is not a power of two from 16 KiB to 64 MiB"),
                );
            }
            e.piece_length = l;
        }
    }
    for (key, into) in [("files", &mut e.files), ("exclude", &mut e.exclude)] {
        *into = list(d, &mut o, key, |d, n, p| {
            let s = d.string(n, p)?;
            if !valid_path_pattern(&s) {
                d.error(
                    n.off,
                    p,
                    format!(
                        "{s:?} is not a pattern: names and *, ? and [...] as path.Match takes them, and ** for any run of directories, split at '/', not starting with one"
                    ),
                );
            }
            Some(s)
        })
        .into_iter()
        .map(|(s, _, _)| s)
        .collect();
    }
    e.check_interval = duration(d, &mut o, "check_interval");
    e.max_files = count(d, &mut o, "max_files", MAX_BT_PUBLISH_FILES as i64);
    e.max_total_bytes = bytes(d, &mut o, "max_total_bytes");
    e.max_hashing = count(d, &mut o, "max_hashing", MAX_BT_PUBLISH_HASHING as i64);
    o.finish(d, BT_PUBLISH_FIELDS, &[]);
    Some(e)
}

fn signed(d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str) -> i64 {
    o.take(key)
        .and_then(|v| d.int(v, &o.at(key), i64::MIN, i64::MAX))
        .unwrap_or(0)
}

/// A torrent's own limits, or a category's.
pub(crate) fn torrent_limits(
    d: &mut Decoder<'_>,
    n: &Node,
    path: &str,
) -> Option<BitTorrentTorrentLimits> {
    let mut o = d.object(n, path)?;
    let l = BitTorrentTorrentLimits {
        upload_rate: signed(d, &mut o, "upload_rate"),
        download_rate: signed(d, &mut o, "download_rate"),
        max_conns: signed(d, &mut o, "max_conns"),
        upload_slots: signed(d, &mut o, "upload_slots"),
        seed_ratio: o
            .take("seed_ratio")
            .and_then(|v| d.number(v, &o.at("seed_ratio")))
            .unwrap_or(0.0),
        seed_time: duration(d, &mut o, "seed_time"),
    };
    o.finish(d, BT_TORRENT_LIMITS_FIELDS, BT_TORRENT_LIMITS_FIT_ONLY);
    Some(l)
}

fn alt_speed(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<BitTorrentAltSpeed> {
    let mut o = d.object(n, path)?;
    let mut a = BitTorrentAltSpeed {
        upload_rate: bytes(d, &mut o, "upload_rate"),
        download_rate: bytes(d, &mut o, "download_rate"),
        time_zone: text(d, &mut o, "time_zone"),
        ..BitTorrentAltSpeed::default()
    };
    let scheds = list(d, &mut o, "schedules", schedule);
    if scheds.len() > MAX_BT_SCHEDULES {
        d.error(
            o.key_off("schedules").unwrap_or(o.off),
            &o.at("schedules"),
            format!("at most {MAX_BT_SCHEDULES} schedules"),
        );
    }
    a.schedules = scheds.into_iter().map(|(s, _, _)| s).collect();
    o.finish(d, BT_ALT_SPEED_FIELDS, &[]);
    Some(a)
}

fn schedule(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<BitTorrentSchedule> {
    let mut o = d.object(n, path)?;
    let mut s = BitTorrentSchedule::default();
    match o.take("days") {
        Some(v) => {
            for (off, day) in d.strings(v, &o.at("days")) {
                let set: &[usize] = match day.trim().to_ascii_lowercase().as_str() {
                    "sun" => &[0],
                    "mon" => &[1],
                    "tue" => &[2],
                    "wed" => &[3],
                    "thu" => &[4],
                    "fri" => &[5],
                    "sat" => &[6],
                    "weekdays" => &[1, 2, 3, 4, 5],
                    "weekend" => &[6, 0],
                    _ => {
                        d.error(
                            off,
                            &o.at("days"),
                            format!(
                                "{day:?} is not a day: mon, tue, wed, thu, fri, sat, sun, weekdays or weekend"
                            ),
                        );
                        &[]
                    }
                };
                for i in set {
                    if let Some(x) = s.days.get_mut(*i) {
                        *x = true;
                    }
                }
            }
        }
        None => s.days = [true; 7],
    }
    let from = o
        .require(d, "from")
        .map(|v| (d.string(v, &o.at("from")), v.off));
    let to = o
        .require(d, "to")
        .map(|v| (d.string(v, &o.at("to")), v.off));
    let bad = |t: &str| format!("{t:?} is not a time of day, HH:MM");
    if let Some((Some(t), off)) = &from {
        match parse_clock(t, false) {
            Some(m) => s.from = m,
            None => d.error(*off, &o.at("from"), bad(t)),
        }
    }
    if let Some((Some(t), off)) = &to {
        match parse_clock(t, true) {
            Some(0) => s.to = 24 * 60,
            Some(m) => s.to = m,
            None => d.error(*off, &o.at("to"), bad(t)),
        }
        if let Some((Some(f), _)) = &from {
            if parse_clock(f, false).is_some() && s.from == s.to {
                d.error(
                    *off,
                    &o.at("to"),
                    format!("from and to are both {f}: the range is empty"),
                );
            }
        }
    }
    o.finish(d, BT_SCHEDULE_FIELDS, &[]);
    Some(s)
}

fn tracker(
    d: &mut Decoder<'_>,
    n: &Node,
    path: &str,
    refs: &mut Vec<crate::media::AuthRef>,
) -> Option<BitTorrentTracker> {
    let mut o = d.object(n, path)?;
    let mut t = BitTorrentTracker::default();
    if let Some((name, off)) = text_at(d, &mut o, "auth") {
        if !name.is_empty() {
            refs.push(crate::media::AuthRef {
                name: name.clone(),
                off,
                path: o.at("auth"),
                library: false,
                needs_key: false,
            });
        }
        t.auth = name;
    }
    if let Some((s, off)) = text_at(d, &mut o, "listen") {
        if !s.is_empty() {
            check_listen(d, &o, &s, off);
        }
        t.listen = s;
    }
    let interval_off = o.key_off("interval").unwrap_or(o.off);
    t.interval = duration(d, &mut o, "interval");
    let min_off = o.key_off("min_interval");
    t.min_interval = duration(d, &mut o, "min_interval");
    let ttl_off = o.key_off("peer_ttl").unwrap_or(interval_off);
    t.peer_ttl = duration(d, &mut o, "peer_ttl");
    t.max_torrents = count(d, &mut o, "max_torrents", MAX_BT_TRACKER_TORRENTS as i64);
    t.max_peers_per_torrent = count(
        d,
        &mut o,
        "max_peers_per_torrent",
        MAX_BT_TRACKER_PEERS_PER_TORRENT as i64,
    );
    t.max_peers = count(d, &mut o, "max_peers", MAX_BT_TRACKER_PEERS as i64);
    t.max_numwant = count(d, &mut o, "max_numwant", MAX_BT_TRACKER_NUMWANT as i64);
    t.max_scrape = count(d, &mut o, "max_scrape", MAX_BT_TRACKER_SCRAPE as i64);
    let allow = list(d, &mut o, "allow", |d, n, p| {
        let s = d.string(n, p)?;
        if parse_info_hash(&s).is_none() {
            d.error(
                n.off,
                p,
                format!("{s:?} is not an info hash: 40 hex digits (v1) or 64 (v2)"),
            );
        }
        Some(s)
    });
    if allow.len() > MAX_BT_TRACKER_ALLOW {
        d.error(
            o.key_off("allow").unwrap_or(o.off),
            &o.at("allow"),
            format!(
                "{} info hashes: at most {MAX_BT_TRACKER_ALLOW}",
                allow.len()
            ),
        );
    }
    t.allow = allow.into_iter().map(|(s, _, _)| s).collect();
    let files = list(d, &mut o, "allow_files", |d, n, p| {
        let s = d.string(n, p)?;
        if s.trim().is_empty() {
            d.error(n.off, p, "a file name may not be empty");
        }
        Some(s)
    });
    t.allow_files = files.into_iter().map(|(s, _, _)| s).collect();
    t.access = access_of(d, &mut o);
    t.console = role_console(d, &mut o);
    if let Some(off) = min_off {
        if t.min_interval > t.interval_or() {
            d.error(
                off,
                &o.at("min_interval"),
                format!(
                    "min_interval {} is longer than the interval, {}",
                    crate::duration::format(t.min_interval),
                    crate::duration::format(t.interval_or())
                ),
            );
        }
    }
    if t.ttl() <= t.interval_or() {
        d.error(
            ttl_off,
            &o.at("peer_ttl"),
            format!(
                "peer_ttl {} is not longer than the interval, {}: every peer would be forgotten \
                 before it announces again",
                crate::duration::format(t.ttl()),
                crate::duration::format(t.interval_or())
            ),
        );
    }
    t.store = store::store(d, &mut o, t.interval_or());
    o.finish(d, BT_TRACKER_FIELDS, &[]);
    Some(t)
}

#[cfg(test)]
mod tests;
