//! `bittorrent.tracker.store` (I159, fit's `BitTorrentTrackerStore`): a store of the swarms that
//! the trackers of several instances share, so that they answer as one; Redis, the one kind, with
//! fit's fields, defaults, bounds and checks (`checkBitTorrentTracker`'s store part).

use std::time::Duration;

use crate::decode::{Decoder, Obj};
use crate::json::Node;
use crate::roles::{count, text_at};
use crate::shared_storage::RedisStorage;

/// The default `store.prefix`: fit's, `fit/bittorrent/tracker/`, as v1 promised it (it was not
/// renamed by decision 037, which renamed the defaults of the fields akit read then; decision row
/// 121): akit's and fit's trackers left at their defaults on one Redis answer as one, their keys
/// and scripts being the same.
pub const DEFAULT_BT_TRACKER_STORE_PREFIX: &str = "fit/bittorrent/tracker/";
/// fit's `DefaultBTTrackerStoreTimeout`: each round trip to the store.
pub const DEFAULT_BT_TRACKER_STORE_TIMEOUT: Duration = Duration::from_secs(2);
/// The longest `store.request_timeout`.
pub const MAX_BT_TRACKER_STORE_TIMEOUT: Duration = Duration::from_secs(60);
/// fit's `DefaultBTTrackerStoreRefresh`: how often a torrent's shared peers are read again.
pub const DEFAULT_BT_TRACKER_STORE_REFRESH: Duration = Duration::from_secs(5);
/// The shortest `store.refresh`.
pub const MIN_BT_TRACKER_STORE_REFRESH: Duration = Duration::from_millis(100);
/// fit's `DefaultBTTrackerStoreQueue`: the announces waiting to be written.
pub const DEFAULT_BT_TRACKER_STORE_QUEUE: usize = 65_536;
/// fit's `DefaultBTTrackerStoreCacheTorrents`: the torrents with a sample of their shared peers.
pub const DEFAULT_BT_TRACKER_STORE_CACHE_TORRENTS: usize = 4096;
/// fit's `DefaultBTTrackerStoreCachePeers`: the peers of each kind a sample holds.
pub const DEFAULT_BT_TRACKER_STORE_CACHE_PEERS: usize = 100;
/// fit's `MaxBTTrackerStoreQueue`.
pub const MAX_BT_TRACKER_STORE_QUEUE: usize = 1 << 20;
/// fit's `MaxBTTrackerStoreCacheTorrents`.
pub const MAX_BT_TRACKER_STORE_CACHE_TORRENTS: usize = 1 << 20;
/// fit's `MaxBTTrackerStoreCachePeers`.
pub const MAX_BT_TRACKER_STORE_CACHE_PEERS: usize = 1000;

const BT_TRACKER_STORE_FIELDS: &[&str] = &[
    "redis",
    "prefix",
    "request_timeout",
    "refresh",
    "queue",
    "cache_torrents",
    "cache_peers",
];

/// `bittorrent.tracker.store`: the store the trackers of several instances share. What is left
/// out is kept empty or zero; the methods give fit's defaults for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BitTorrentTrackerStore {
    /// `redis`: the Redis server or primary (6.2 or later, or Valkey) the swarms are shared
    /// through; the one kind, always set once the config is checked.
    pub redis: RedisStorage,
    /// `prefix`: what the store's keys start with; [`DEFAULT_BT_TRACKER_STORE_PREFIX`] when left
    /// out or empty.
    pub prefix: String,
    /// `request_timeout`: each round trip, connecting included;
    /// [`DEFAULT_BT_TRACKER_STORE_TIMEOUT`] when left out or 0, at most a minute.
    pub request_timeout: Duration,
    /// `refresh`: how often a torrent's shared peers are read again;
    /// [`DEFAULT_BT_TRACKER_STORE_REFRESH`] when left out or 0, at least 100ms and shorter than
    /// the interval.
    pub refresh: Duration,
    /// `queue`: [`DEFAULT_BT_TRACKER_STORE_QUEUE`] when left out or 0.
    pub queue: usize,
    /// `cache_torrents`: [`DEFAULT_BT_TRACKER_STORE_CACHE_TORRENTS`] when left out or 0.
    pub cache_torrents: usize,
    /// `cache_peers`: [`DEFAULT_BT_TRACKER_STORE_CACHE_PEERS`] when left out or 0.
    pub cache_peers: usize,
}

impl BitTorrentTrackerStore {
    /// `prefix`, or its default.
    #[must_use]
    pub fn key_prefix(&self) -> &str {
        if self.prefix.is_empty() {
            DEFAULT_BT_TRACKER_STORE_PREFIX
        } else {
            &self.prefix
        }
    }

    /// `request_timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        nonzero(self.request_timeout, DEFAULT_BT_TRACKER_STORE_TIMEOUT)
    }

    /// `refresh`, or its default.
    #[must_use]
    pub fn refresh_or(&self) -> Duration {
        nonzero(self.refresh, DEFAULT_BT_TRACKER_STORE_REFRESH)
    }

    /// `queue`, or its default.
    #[must_use]
    pub fn queue_or(&self) -> usize {
        or(self.queue, DEFAULT_BT_TRACKER_STORE_QUEUE)
    }

    /// `cache_torrents`, or its default.
    #[must_use]
    pub fn torrents(&self) -> usize {
        or(self.cache_torrents, DEFAULT_BT_TRACKER_STORE_CACHE_TORRENTS)
    }

    /// `cache_peers`, or its default.
    #[must_use]
    pub fn peers(&self) -> usize {
        or(self.cache_peers, DEFAULT_BT_TRACKER_STORE_CACHE_PEERS)
    }
}

fn or(v: usize, default: usize) -> usize {
    if v == 0 { default } else { v }
}

fn nonzero(v: Duration, default: Duration) -> Duration {
    if v.is_zero() { default } else { v }
}

/// Decodes the tracker's `store` in `o`, checked against the tracker's `interval` (its default
/// filled in); `None` when left out or not an object, or without `redis` (an error).
pub(crate) fn store(
    d: &mut Decoder<'_>,
    o: &mut Obj<'_>,
    interval: Duration,
) -> Option<BitTorrentTrackerStore> {
    let n: &Node = o.take("store")?;
    let path = o.at("store");
    let mut s = d.object(n, &path)?;
    let redis = s
        .take("redis")
        .and_then(|v| crate::shared_storage::redis(d, v, &s.at("redis")));
    let has_redis = s.has("redis");
    let prefix = text_at(d, &mut s, "prefix")
        .map(|p| p.0)
        .unwrap_or_default();
    let mut request_timeout = Duration::ZERO;
    if let Some(v) = s.take("request_timeout") {
        if let Some(t) = d.duration(v, &s.at("request_timeout")) {
            if t > MAX_BT_TRACKER_STORE_TIMEOUT {
                d.error(
                    v.off,
                    &s.at("request_timeout"),
                    format!("{} is too long: at most 1m", crate::duration::format(t)),
                );
            }
            request_timeout = t;
        }
    }
    let mut refresh = Duration::ZERO;
    let refresh_off = s.key_off("refresh").unwrap_or(s.off);
    if let Some(v) = s.take("refresh") {
        refresh = d.duration(v, &s.at("refresh")).unwrap_or_default();
    }
    let r = nonzero(refresh, DEFAULT_BT_TRACKER_STORE_REFRESH);
    if r < MIN_BT_TRACKER_STORE_REFRESH {
        d.error(
            refresh_off,
            &s.at("refresh"),
            format!(
                "{} is too short: at least 100ms",
                crate::duration::format(r)
            ),
        );
    } else if r >= interval {
        d.error(
            refresh_off,
            &s.at("refresh"),
            format!(
                "refresh {} is not shorter than the interval, {}",
                crate::duration::format(r),
                crate::duration::format(interval)
            ),
        );
    }
    let queue = count(d, &mut s, "queue", MAX_BT_TRACKER_STORE_QUEUE as i64);
    let cache_torrents = count(
        d,
        &mut s,
        "cache_torrents",
        MAX_BT_TRACKER_STORE_CACHE_TORRENTS as i64,
    );
    let cache_peers = count(
        d,
        &mut s,
        "cache_peers",
        MAX_BT_TRACKER_STORE_CACHE_PEERS as i64,
    );
    s.finish(d, BT_TRACKER_STORE_FIELDS, &[]);
    if !has_redis {
        d.error(
            n.off,
            &path,
            "set redis: the one kind of shared tracker store",
        );
        return None;
    }
    Some(BitTorrentTrackerStore {
        redis: redis?,
        prefix,
        request_timeout,
        refresh,
        queue,
        cache_torrents,
        cache_peers,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]

    use std::time::Duration;

    use super::*;

    fn load(doc: &str) -> Result<crate::Config, String> {
        crate::from_json(doc, None).map_err(|e| e.to_string())
    }

    /// fit's `TestBitTorrentTrackerChecks`, its store's part.
    #[test]
    fn checks() {
        let tracker = |js: &str| format!(r#"{{"bittorrent": {{"tracker": {js}}}}}"#);
        for (doc, want) in [
            (
                tracker(r#"{"store": {}}"#),
                "set redis: the one kind of shared tracker store",
            ),
            (
                tracker(r#"{"store": {"redis": {"address": "nope"}}}"#),
                "is not a host and port",
            ),
            (
                tracker(r#"{"store": {"redis": {"username": "u"}}}"#),
                "username needs password_file",
            ),
            (
                tracker(r#"{"store": {"redis": {"ca_file": "ca.pem"}}}"#),
                "ca_file needs tls",
            ),
            (
                tracker(r#"{"store": {"redis": {}, "refresh": "10ms"}}"#),
                "10ms is too short",
            ),
            (
                tracker(r#"{"interval": "5m", "store": {"redis": {}, "refresh": "5m"}}"#),
                "is not shorter than the interval",
            ),
            (
                tracker(r#"{"store": {"redis": {}, "request_timeout": "2m"}}"#),
                "at most 1m",
            ),
            (
                tracker(r#"{"store": {"redis": {}, "queue": 2000000}}"#),
                "queue",
            ),
            (
                tracker(r#"{"store": {"redis": {}, "cache_peers": 1001}}"#),
                "cache_peers",
            ),
            (tracker(r#"{"store": {"redis": {}, "nope": 1}}"#), "nope"),
        ] {
            match load(&doc) {
                Err(e) => assert!(e.contains(want), "{doc}: {e}, want {want:?}"),
                Ok(_) => panic!("{doc} was taken"),
            }
        }
    }

    #[test]
    fn defaults_and_settings() {
        let c = load(
            r#"{"bittorrent": {"tracker": {"store": {"redis": {"address": "10.0.0.1:6379"}, "refresh": "1s"}}}}"#,
        )
        .unwrap();
        let st = c.bittorrent.unwrap().tracker.unwrap().store.unwrap();
        assert_eq!(st.redis.address, "10.0.0.1:6379");
        assert_eq!(st.key_prefix(), DEFAULT_BT_TRACKER_STORE_PREFIX);
        assert_eq!(st.timeout(), Duration::from_secs(2));
        assert_eq!(st.refresh_or(), Duration::from_secs(1));
        assert_eq!(
            (st.queue_or(), st.torrents(), st.peers()),
            (65_536, 4096, 100)
        );
        let c = load(
            r#"{"bittorrent": {"tracker": {"store": {"redis": {}, "prefix": "p/", "request_timeout": "1s", "queue": 1, "cache_torrents": 2, "cache_peers": 3}}}}"#,
        )
        .unwrap();
        let st = c.bittorrent.unwrap().tracker.unwrap().store.unwrap();
        assert_eq!(st.redis.address, crate::DEFAULT_REDIS_ADDRESS);
        assert_eq!(st.key_prefix(), "p/");
        assert_eq!(st.timeout(), Duration::from_secs(1));
        assert_eq!(st.refresh_or(), Duration::from_secs(5));
        assert_eq!((st.queue_or(), st.torrents(), st.peers()), (1, 2, 3));
    }
}
