//! The shared store in Redis (fit's `sharedstore/redis.go`), on akit-tls's Redis client (I62's):
//! fit's keys and scripts, byte for byte, so that akit's and fit's trackers on one prefix answer
//! as one. The keys, under the prefix P:
//!
//! ```text
//! P torrents        a sorted set of the torrents' info hashes in hex, each scored by the latest
//!                   expiry of its peers (ms, Redis's clock): the index max_torrents bounds and
//!                   sweeps read
//! P peers           how many peers are kept in all, for max_peers
//! P t/<hash>/s      a sorted set of the seeders' peer IDs, by expiry
//! P t/<hash>/l      the leechers alike
//! P t/<hash>/a      a hash of each peer's addresses, by peer ID
//! P t/<hash>/n      a hash of the torrent's completed count, field d
//! ```
//!
//! Every change is made by a script, so that the counts stay true: a peer is in one of its
//! torrent's sets at most, and a torrent left without peers loses its keys and leaves the index.
//! Keys never expire of themselves; expired peers are removed by the announces of their torrent
//! and, a whole torrent at a time, by sweeps. A script is run by its SHA-1 (`EVALSHA`), and
//! again by its source when Redis does not have it.

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddrV4, SocketAddrV6};
use std::sync::Arc;
use std::time::{Duration, Instant};

use akit_config::bittorrent::{BitTorrentTrackerStore, MAX_BT_TRACKER_TORRENTS};
use akit_tls::{RedisClient, RedisError, RedisReply as Reply};

use super::{
    Backend, Bounds, Config, Counts, Id, Outcome, RemotePeer, SharedStore, Snapshot, Write,
};
use crate::tracker::serve::hex;

/// Redis's clock in milliseconds, in a script.
const REDIS_NOW: &str = "local t = redis.call('TIME')
local now = tonumber(t[1]) * 1000 + math.floor(tonumber(t[2]) / 1000)
";

/// Writes an announce. KEYS: index, seeders, leechers, addresses, counts, peers. ARGV: the hash
/// in hex, the peer ID, its addresses, 1 for a seeder, the event (0, 1 completed, 3 stopped),
/// the write's age in ms, the TTL in ms, max_torrents, max_peers_per_torrent, max_peers. It
/// returns an outcome.
const ANNOUNCE: &str = "local function prune(k)
  local ex = redis.call('ZRANGEBYSCORE', k, '-inf', now, 'LIMIT', 0, 256)
  if #ex > 0 then
    redis.call('ZREM', k, unpack(ex))
    redis.call('HDEL', KEYS[4], unpack(ex))
    redis.call('DECRBY', KEYS[6], #ex)
  end
end
local function cleanup()
  if redis.call('ZCARD', KEYS[2]) + redis.call('ZCARD', KEYS[3]) == 0 then
    redis.call('DEL', KEYS[2], KEYS[3], KEYS[4], KEYS[5])
    redis.call('ZREM', KEYS[1], ARGV[1])
  end
end
prune(KEYS[2])
prune(KEYS[3])
local id = ARGV[2]
local seeder = ARGV[4] == '1'
local mine, other = KEYS[3], KEYS[2]
if seeder then mine, other = KEYS[2], KEYS[3] end
local inMine = redis.call('ZSCORE', mine, id)
local inOther = redis.call('ZSCORE', other, id)
if ARGV[5] == '3' then
  if inMine or inOther then
    redis.call('ZREM', mine, id)
    redis.call('ZREM', other, id)
    redis.call('HDEL', KEYS[4], id)
    redis.call('DECR', KEYS[6])
  end
  cleanup()
  return 0
end
local expires = now - tonumber(ARGV[6]) + tonumber(ARGV[7])
if expires <= now then
  cleanup()
  return 0
end
if not inMine and not inOther then
  if not redis.call('ZSCORE', KEYS[1], ARGV[1]) and redis.call('ZCARD', KEYS[1]) >= tonumber(ARGV[8]) then return 1 end
  if redis.call('ZCARD', KEYS[2]) + redis.call('ZCARD', KEYS[3]) >= tonumber(ARGV[9]) then
    cleanup()
    return 2
  end
  if tonumber(redis.call('GET', KEYS[6]) or '0') >= tonumber(ARGV[10]) then
    cleanup()
    return 3
  end
  redis.call('INCR', KEYS[6])
end
if inOther then redis.call('ZREM', other, id) end
redis.call('ZADD', mine, expires, id)
redis.call('HSET', KEYS[4], id, ARGV[3])
if ARGV[5] == '1' and seeder and not inMine then redis.call('HINCRBY', KEYS[5], 'd', 1) end
local cur = redis.call('ZSCORE', KEYS[1], ARGV[1])
if not cur or tonumber(cur) < expires then redis.call('ZADD', KEYS[1], expires, ARGV[1]) end
return 0
";

/// Reads a sample of a torrent. KEYS: seeders, leechers, addresses, counts. ARGV: the peers of
/// each kind wanted. It returns Redis's time, the seeders, the leechers and the completed count,
/// then for the seeders and the leechers each a list of ID, expiry, addresses.
const FETCH: &str = "local out = {now, redis.call('ZCOUNT', KEYS[1], '(' .. now, '+inf'),
  redis.call('ZCOUNT', KEYS[2], '(' .. now, '+inf'), tonumber(redis.call('HGET', KEYS[4], 'd') or '0')}
local n = tonumber(ARGV[1])
for i = 1, 2 do
  local list = {}
  if n > 0 then
    local r = redis.call('ZRANDMEMBER', KEYS[i], n, 'WITHSCORES')
    local ids, scores = {}, {}
    for j = 1, #r, 2 do
      if tonumber(r[j + 1]) > now then
        ids[#ids + 1] = r[j]
        scores[#scores + 1] = r[j + 1]
      end
    end
    if #ids > 0 then
      local addrs = redis.call('HMGET', KEYS[3], unpack(ids))
      for j = 1, #ids do
        if addrs[j] then
          list[#list + 1] = ids[j]
          list[#list + 1] = scores[j]
          list[#list + 1] = addrs[j]
        end
      end
    end
  end
  out[#out + 1] = list
end
return out
";

/// Lists torrents whose peers have all expired. KEYS: index. ARGV: how many at most.
const EXPIRED: &str =
    "return redis.call('ZRANGEBYSCORE', KEYS[1], '-inf', now, 'LIMIT', 0, tonumber(ARGV[1]))";

/// Removes a torrent whose peers have all expired, if they still have. KEYS: index, seeders,
/// leechers, addresses, counts, peers. ARGV: the hash in hex.
const DROP: &str = "local sc = redis.call('ZSCORE', KEYS[1], ARGV[1])
if sc and tonumber(sc) > now then return 0 end
local n = redis.call('ZCARD', KEYS[2]) + redis.call('ZCARD', KEYS[3])
redis.call('DEL', KEYS[2], KEYS[3], KEYS[4], KEYS[5])
if n > 0 then redis.call('DECRBY', KEYS[6], n) end
redis.call('ZREM', KEYS[1], ARGV[1])
return 1
";

/// A script: its source, Redis's clock first, and its SHA-1 in hex.
#[derive(Debug)]
pub(crate) struct Script {
    pub(crate) src: String,
    pub(crate) sha: String,
}

impl Script {
    fn new(body: &str) -> Script {
        let src = format!("{REDIS_NOW}{body}");
        let sha = hex(&akio_crypto::hash::Sha1::digest(src.as_bytes()));
        Script { src, sha }
    }
}

/// The four scripts.
#[derive(Debug)]
pub(crate) struct Scripts {
    pub(crate) announce: Script,
    pub(crate) fetch: Script,
    pub(crate) expired: Script,
    pub(crate) drop: Script,
}

impl Scripts {
    pub(crate) fn new() -> Scripts {
        Scripts {
            announce: Script::new(ANNOUNCE),
            fetch: Script::new(FETCH),
            expired: Script::new(EXPIRED),
            drop: Script::new(DROP),
        }
    }
}

/// A script's run of a pipeline.
struct Call<'a> {
    s: &'a Script,
    keys: Vec<Vec<u8>>,
    args: Vec<Vec<u8>>,
}

impl Call<'_> {
    fn cmd(&self, eval: bool) -> Vec<Vec<u8>> {
        let (op, body) = if eval {
            ("EVAL", &self.s.src)
        } else {
            ("EVALSHA", &self.s.sha)
        };
        let mut out = Vec::with_capacity(
            self.keys
                .len()
                .saturating_add(self.args.len())
                .saturating_add(3),
        );
        out.push(op.as_bytes().to_vec());
        out.push(body.as_bytes().to_vec());
        out.push(self.keys.len().to_string().into_bytes());
        out.extend(self.keys.iter().cloned());
        out.extend(self.args.iter().cloned());
        out
    }
}

/// The swarms in Redis: the store's thread and listings share the client's connections.
pub(crate) struct RedisBackend {
    c: RedisClient,
    prefix: String,
    scripts: Scripts,
}

/// The store of `store`, shared through its Redis, with `cfg`. It does not connect: its thread
/// does, and goes on doing so while the server cannot be reached. An error is a TLS file that
/// does not read, or a thread or engine that does not start.
pub(crate) fn open(store: &BitTorrentTrackerStore, cfg: Config) -> Result<SharedStore, String> {
    let b = RedisBackend::new(store, cfg.timeout)?;
    SharedStore::start(Arc::new(b), cfg)
}

fn err(e: RedisError) -> String {
    e.text()
}

fn int(v: impl ToString) -> Vec<u8> {
    v.to_string().into_bytes()
}

impl RedisBackend {
    pub(crate) fn new(
        store: &BitTorrentTrackerStore,
        timeout: Duration,
    ) -> Result<RedisBackend, String> {
        Ok(RedisBackend {
            c: RedisClient::new(&store.redis, timeout)?,
            prefix: store.key_prefix().to_owned(),
            scripts: Scripts::new(),
        })
    }

    fn key(&self, rest: &str) -> Vec<u8> {
        format!("{}{rest}", self.prefix).into_bytes()
    }

    /// The keys of torrent `hex_hash`: seeders, leechers, addresses, counts.
    fn torrent_keys(&self, hex_hash: &str) -> [Vec<u8>; 4] {
        let base = format!("{}t/{hex_hash}", self.prefix);
        ["/s", "/l", "/a", "/n"].map(|k| format!("{base}{k}").into_bytes())
    }

    /// Runs `calls` in one pipeline, those whose script Redis does not have again with its
    /// source, and returns their replies.
    fn run(&self, calls: &[Call<'_>], deadline: Instant) -> Result<Vec<Reply>, String> {
        let cmds: Vec<Vec<Vec<u8>>> = calls.iter().map(|c| c.cmd(false)).collect();
        let mut vs = self.c.pipeline(&cmds, deadline).map_err(err)?;
        let again: Vec<usize> = vs
            .iter()
            .enumerate()
            .filter(|(_, v)| matches!(v, Reply::Error(e) if e.starts_with("NOSCRIPT")))
            .map(|(i, _)| i)
            .collect();
        if !again.is_empty() {
            let cmds: Vec<Vec<Vec<u8>>> = again
                .iter()
                .filter_map(|i| calls.get(*i))
                .map(|c| c.cmd(true))
                .collect();
            let more = self.c.pipeline(&cmds, deadline).map_err(err)?;
            for (i, v) in again.into_iter().zip(more) {
                if let Some(slot) = vs.get_mut(i) {
                    *slot = v;
                }
            }
        }
        Ok(vs)
    }
}

/// A peer's addresses packed as fit packs them: a byte of flags (1 IPv4, 2 IPv6), then 6 bytes
/// of IPv4 and port, then 18 of IPv6 and port, each if set.
pub(crate) fn encode_addrs(v4: Option<SocketAddrV4>, v6: Option<SocketAddrV6>) -> Vec<u8> {
    let mut b = Vec::with_capacity(25);
    b.push(0u8);
    let mut flags = 0u8;
    if let Some(a) = v4 {
        flags |= 1;
        b.extend_from_slice(&a.ip().octets());
        b.extend_from_slice(&a.port().to_be_bytes());
    }
    if let Some(a) = v6 {
        flags |= 2;
        b.extend_from_slice(&a.ip().octets());
        b.extend_from_slice(&a.port().to_be_bytes());
    }
    if let Some(f) = b.first_mut() {
        *f = flags;
    }
    b
}

/// The addresses [`encode_addrs`] packed; `None` for bytes it did not pack.
pub(crate) fn decode_addrs(s: &[u8]) -> Option<(Option<SocketAddrV4>, Option<SocketAddrV6>)> {
    let (&flags, mut rest) = s.split_first()?;
    if flags & !3 != 0 {
        return None;
    }
    let mut v4 = None;
    let mut v6 = None;
    if flags & 1 != 0 {
        let (a, r) = rest.split_first_chunk::<6>()?;
        let [a0, a1, a2, a3, p0, p1] = *a;
        v4 = Some(SocketAddrV4::new(
            Ipv4Addr::new(a0, a1, a2, a3),
            u16::from_be_bytes([p0, p1]),
        ));
        rest = r;
    }
    if flags & 2 != 0 {
        let (a, r) = rest.split_first_chunk::<18>()?;
        let (ip, port) = a.split_first_chunk::<16>()?;
        let [p0, p1] = <[u8; 2]>::try_from(port).ok()?;
        v6 = Some(SocketAddrV6::new(
            Ipv6Addr::from(*ip),
            u16::from_be_bytes([p0, p1]),
            0,
            0,
        ));
        rest = r;
    }
    rest.is_empty().then_some((v4, v6))
}

fn text(r: &Reply) -> Option<&[u8]> {
    match r {
        Reply::Bulk(b) => Some(b),
        Reply::Simple(s) => Some(s.as_bytes()),
        _ => None,
    }
}

/// Reads the fetch script's reply, `None` for one it cannot read; the peers' expiries moved to
/// this instance's clock, at `now`.
pub(crate) fn parse_sample(v: &Reply, now: Instant) -> Option<Snapshot> {
    let Reply::Array(e) = v else { return None };
    let [
        Reply::Int(redis_ms),
        Reply::Int(c),
        Reply::Int(i),
        Reply::Int(d),
        seeders,
        leechers,
    ] = e.as_slice()
    else {
        return None;
    };
    let n = |x: &i64| u32::try_from(*x).unwrap_or(if *x < 0 { 0 } else { u32::MAX });
    let mut sn = Snapshot {
        at: now,
        counts: Counts {
            complete: n(c),
            incomplete: n(i),
            downloaded: n(d),
        },
        lists: [Vec::new(), Vec::new()],
    };
    // The seeders first: the lists are leechers, seeders.
    for (which, list) in [(1usize, seeders), (0, leechers)] {
        let Reply::Array(items) = list else { continue };
        for t in items.chunks_exact(3) {
            let [id, score, addrs] = t else { continue };
            let (Some(id), Some(score), Some(addrs)) = (text(id), text(score), text(addrs)) else {
                continue;
            };
            let Ok(id) = Id::try_from(id) else { continue };
            let Some(exp) = std::str::from_utf8(score)
                .ok()
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|f| f.is_finite())
            else {
                continue;
            };
            let Some((v4, v6)) = decode_addrs(addrs) else {
                continue;
            };
            // Whole milliseconds, as fit's int64(exp), clamped.
            #[allow(clippy::cast_possible_truncation)]
            let exp = exp.clamp(i64::MIN as f64, i64::MAX as f64) as i64;
            let left = exp.saturating_sub(*redis_ms);
            let expires = if left >= 0 {
                now.checked_add(Duration::from_millis(left.unsigned_abs()))
            } else {
                now.checked_sub(Duration::from_millis(left.unsigned_abs()))
            }
            .unwrap_or(now);
            if let Some(l) = sn.lists.get_mut(which) {
                l.push(RemotePeer {
                    id,
                    v4,
                    v6,
                    expires,
                });
            }
        }
    }
    Some(sn)
}

impl Backend for RedisBackend {
    fn kind(&self) -> &'static str {
        "redis"
    }

    fn write(
        &self,
        ws: &[Write],
        b: &Bounds,
        now: Instant,
        deadline: Instant,
    ) -> Result<Vec<Outcome>, String> {
        let (idx, peers) = (self.key("torrents"), self.key("peers"));
        let ttl = int(b.ttl.as_millis());
        let (mt, mp, ma) = (int(b.torrents), int(b.per_torrent), int(b.peers));
        let calls: Vec<Call<'_>> = ws
            .iter()
            .map(|w| {
                let hh = hex(&w.h);
                let [s, l, a, n] = self.torrent_keys(&hh);
                let event = if w.stopped {
                    "3"
                } else if w.completed {
                    "1"
                } else {
                    "0"
                };
                let age = now.saturating_duration_since(w.at).as_millis();
                Call {
                    s: &self.scripts.announce,
                    keys: vec![idx.clone(), s, l, a, n, peers.clone()],
                    args: vec![
                        hh.into_bytes(),
                        w.id.to_vec(),
                        encode_addrs(w.v4, w.v6),
                        if w.seeder {
                            b"1".to_vec()
                        } else {
                            b"0".to_vec()
                        },
                        event.as_bytes().to_vec(),
                        int(age),
                        ttl.clone(),
                        mt.clone(),
                        mp.clone(),
                        ma.clone(),
                    ],
                }
            })
            .collect();
        let vs = self.run(&calls, deadline)?;
        Ok(vs
            .iter()
            .map(|v| match v {
                Reply::Int(0) => Outcome::Ok,
                Reply::Int(1) => Outcome::Full,
                Reply::Int(2) => Outcome::SwarmFull,
                Reply::Int(3) => Outcome::PeersFull,
                _ => Outcome::Failed,
            })
            .collect())
    }

    fn fetch(
        &self,
        hs: &[Id],
        peers: usize,
        now: Instant,
        deadline: Instant,
    ) -> Result<Vec<Option<Snapshot>>, String> {
        let calls: Vec<Call<'_>> = hs
            .iter()
            .map(|h| Call {
                s: &self.scripts.fetch,
                keys: self.torrent_keys(&hex(h)).to_vec(),
                args: vec![int(peers)],
            })
            .collect();
        let vs = self.run(&calls, deadline)?;
        Ok(vs.iter().map(|v| parse_sample(v, now)).collect())
    }

    fn totals(&self, deadline: Instant) -> Result<(usize, usize), String> {
        let vs = self
            .c
            .pipeline(
                &[
                    vec![b"ZCARD".to_vec(), self.key("torrents")],
                    vec![b"GET".to_vec(), self.key("peers")],
                ],
                deadline,
            )
            .map_err(err)?;
        let (t, p) = match vs.as_slice() {
            [t, p] => (t, p),
            _ => return Err("redis: replies missing".to_owned()),
        };
        let t = match t {
            Reply::Int(n) => usize::try_from(*n).unwrap_or(0),
            Reply::Error(e) => return Err(e.clone()),
            _ => return Err("ZCARD: a reply that is not an integer".to_owned()),
        };
        let p = match p {
            Reply::Error(e) => return Err(e.clone()),
            r => text(r)
                .and_then(|b| std::str::from_utf8(b).ok())
                .and_then(|s| s.parse::<i64>().ok())
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(0),
        };
        Ok((t, p))
    }

    fn sweep(&self, max: usize, deadline: Instant) -> Result<usize, String> {
        let idx = self.key("torrents");
        let vs = self.run(
            &[Call {
                s: &self.scripts.expired,
                keys: vec![idx.clone()],
                args: vec![int(max)],
            }],
            deadline,
        )?;
        let listed = match vs.first() {
            Some(Reply::Array(a)) => a,
            Some(Reply::Error(e)) => return Err(e.clone()),
            Some(Reply::Nil) => return Ok(0),
            _ => return Err("sweep: a reply that is not a list".to_owned()),
        };
        if listed.is_empty() {
            return Ok(0);
        }
        let peers = self.key("peers");
        let calls: Vec<Call<'_>> = listed
            .iter()
            .filter_map(text)
            .map(|hh| {
                let hh = String::from_utf8_lossy(hh);
                let [s, l, a, n] = self.torrent_keys(&hh);
                Call {
                    s: &self.scripts.drop,
                    keys: vec![idx.clone(), s, l, a, n, peers.clone()],
                    args: vec![hh.as_bytes().to_vec()],
                }
            })
            .collect();
        let dropped = self.run(&calls, deadline)?;
        if let Some(Reply::Error(e)) = dropped.iter().find(|v| matches!(v, Reply::Error(_))) {
            return Err(e.clone());
        }
        // What was listed counts, dropped or not, so that a batch of torrents announced to
        // meanwhile does not end the sweep early.
        Ok(calls.len())
    }

    fn scan(
        &self,
        deadline: Instant,
        timeout: Duration,
        f: &mut dyn FnMut(Id, Counts) -> bool,
    ) -> Result<(), String> {
        let idx = self.key("torrents");
        let round = || {
            Instant::now()
                .checked_add(timeout)
                .unwrap_or(deadline)
                .min(deadline)
        };
        let mut cursor = b"0".to_vec();
        let mut seen = 0usize;
        while seen <= MAX_BT_TRACKER_TORRENTS.saturating_mul(2) {
            if Instant::now() >= deadline {
                return Err("listing: timed out".to_owned());
            }
            let v = self
                .c
                .run(
                    &[b"ZSCAN".as_slice(), &idx, &cursor, b"COUNT", b"512"],
                    round(),
                )
                .map_err(err)?;
            let Reply::Array(v) = v else {
                return Err("ZSCAN: a reply that is not a cursor and members".to_owned());
            };
            let [next, Reply::Array(members)] = v.as_slice() else {
                return Err("ZSCAN: a reply that is not a cursor and members".to_owned());
            };
            cursor = text(next).map(<[u8]>::to_vec).unwrap_or_default();
            let hs: Vec<Id> = members
                .chunks(2)
                .filter_map(|m| m.first().and_then(text))
                .filter_map(|m| {
                    let s = std::str::from_utf8(m).ok()?;
                    akit_config::bittorrent::parse_info_hash(s).filter(|_| s.len() == 40)
                })
                .collect();
            seen = seen.saturating_add(hs.len());
            if !hs.is_empty() {
                let calls: Vec<Call<'_>> = hs
                    .iter()
                    .map(|h| Call {
                        s: &self.scripts.fetch,
                        keys: self.torrent_keys(&hex(h)).to_vec(),
                        args: vec![b"0".to_vec()],
                    })
                    .collect();
                let vs = self.run(&calls, round())?;
                for (h, v) in hs.iter().zip(&vs) {
                    let Some(sn) = parse_sample(v, Instant::now()) else {
                        continue;
                    };
                    if !sn.counts.any() {
                        continue;
                    }
                    if !f(*h, sn.counts) {
                        return Ok(());
                    }
                }
            }
            if cursor.is_empty() || cursor == b"0" {
                return Ok(());
            }
        }
        Ok(())
    }

    fn close(&self) {
        self.c.close();
    }
}
