//! A stand-in Redis on port 0 for the shared store's tests (I159), as fit's fake stands in for
//! its store: RESP2 over TCP, a password, and the commands the store sends, its four scripts
//! run by their semantics (fit's Lua, line by line, in Rust) on a keyspace of sorted sets,
//! hashes and integers. A script is known by its SHA-1 only once `EVAL` ran it: an `EVALSHA`
//! before is answered `NOSCRIPT`, as Redis answers it. `pause` holds every command until
//! resumed, as fit's tests `docker pause` their Redis.

use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{SystemTime, UNIX_EPOCH};

use akit_config::RedisStorage;
use akit_config::bittorrent::BitTorrentTrackerStore;

/// A temporary directory of its own, removed when dropped.
pub(crate) struct TempDir(pub(crate) std::path::PathBuf);

impl TempDir {
    pub(crate) fn new(name: &str) -> TempDir {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let d = std::env::temp_dir().join(format!(
            "akit-{name}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        TempDir(d)
    }

    /// Writes `data` to `name` in it, and returns its path.
    pub(crate) fn file(&self, name: &str, data: &str) -> String {
        let p = self.0.join(name);
        std::fs::write(&p, data).unwrap();
        p.display().to_string()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug, Clone, Copy)]
enum Kind {
    Announce,
    Fetch,
    Expired,
    Drop,
}

#[derive(Default)]
struct Keyspace {
    z: HashMap<Vec<u8>, HashMap<Vec<u8>, i64>>,
    h: HashMap<Vec<u8>, HashMap<Vec<u8>, Vec<u8>>>,
    n: HashMap<Vec<u8>, i64>,
}

struct State {
    password: Option<String>,
    ks: Mutex<Keyspace>,
    paused: Mutex<bool>,
    resumed: Condvar,
    stop: AtomicBool,
    conns: Mutex<Vec<TcpStream>>,
    scripts: Mutex<HashMap<String, Kind>>,
    evals: AtomicUsize,
    shas: AtomicUsize,
}

/// The stand-in, stopped when dropped.
pub(crate) struct StandIn {
    pub(crate) addr: SocketAddr,
    st: Arc<State>,
    accept: Option<JoinHandle<()>>,
}

impl StandIn {
    /// Listens on 127.0.0.1, port 0, asking for `password` when set.
    pub(crate) fn start(password: Option<&str>) -> StandIn {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let st = Arc::new(State {
            password: password.map(str::to_owned),
            ks: Mutex::default(),
            paused: Mutex::new(false),
            resumed: Condvar::new(),
            stop: AtomicBool::new(false),
            conns: Mutex::default(),
            scripts: Mutex::default(),
            evals: AtomicUsize::new(0),
            shas: AtomicUsize::new(0),
        });
        let s2 = Arc::clone(&st);
        let accept = std::thread::Builder::new()
            .name("redis stand-in".to_owned())
            .spawn(move || {
                for c in l.incoming() {
                    if s2.stop.load(Ordering::SeqCst) {
                        return;
                    }
                    let Ok(c) = c else { continue };
                    if let Ok(dup) = c.try_clone() {
                        s2.conns.lock().unwrap().push(dup);
                    }
                    let s3 = Arc::clone(&s2);
                    let _ = std::thread::Builder::new()
                        .name("redis stand-in conn".to_owned())
                        .spawn(move || serve(&s3, c));
                }
            })
            .unwrap();
        StandIn {
            addr,
            st,
            accept: Some(accept),
        }
    }

    /// The tracker's `store` on it, under `prefix`, with the password in `password_file`, and
    /// database 3.
    pub(crate) fn store_config(&self, prefix: &str, password_file: &str) -> BitTorrentTrackerStore {
        StandIn::config_of(&self.addr.to_string(), password_file, prefix)
    }

    pub(crate) fn config_of(
        address: &str,
        password_file: &str,
        prefix: &str,
    ) -> BitTorrentTrackerStore {
        BitTorrentTrackerStore {
            redis: RedisStorage {
                address: address.to_owned(),
                username: String::new(),
                password_file: password_file.to_owned(),
                db: 3,
                tls: false,
                tls_files: akit_config::ClientTlsFiles::default(),
            },
            prefix: prefix.to_owned(),
            request_timeout: std::time::Duration::ZERO,
            refresh: std::time::Duration::ZERO,
            queue: 0,
            cache_torrents: 0,
            cache_peers: 0,
        }
    }

    /// Holds every command (`true`) until resumed (`false`).
    pub(crate) fn pause(&self, paused: bool) {
        *self.st.paused.lock().unwrap() = paused;
        self.st.resumed.notify_all();
    }

    /// The `EVAL`s and the `EVALSHA`s run.
    pub(crate) fn script_calls(&self) -> (usize, usize) {
        (
            self.st.evals.load(Ordering::SeqCst),
            self.st.shas.load(Ordering::SeqCst),
        )
    }

    /// Every key kept.
    pub(crate) fn keys(&self) -> BTreeSet<String> {
        let ks = self.st.ks.lock().unwrap();
        ks.z.keys()
            .chain(ks.h.keys())
            .chain(ks.n.keys())
            .map(|k| String::from_utf8_lossy(k).into_owned())
            .collect()
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        self.st.stop.store(true, Ordering::SeqCst);
        self.pause(false);
        let _ = TcpStream::connect(self.addr);
        for c in self.st.conns.lock().unwrap().drain(..) {
            let _ = c.shutdown(Shutdown::Both);
        }
        if let Some(t) = self.accept.take() {
            let _ = t.join();
        }
    }
}

/// One RESP2 command: an array of bulk strings; `None` at the end of the stream or on what is
/// not one.
fn read_command(r: &mut impl BufRead) -> Option<Vec<Vec<u8>>> {
    let mut line = String::new();
    if r.read_line(&mut line).ok()? == 0 {
        return None;
    }
    let n: usize = line.trim_end().strip_prefix('*')?.parse().ok()?;
    let mut args = Vec::with_capacity(n);
    for _ in 0..n {
        line.clear();
        r.read_line(&mut line).ok()?;
        let len: usize = line.trim_end().strip_prefix('$')?.parse().ok()?;
        let mut b = vec![0u8; len + 2];
        r.read_exact(&mut b).ok()?;
        b.truncate(len);
        args.push(b);
    }
    Some(args)
}

fn serve(st: &State, c: TcpStream) {
    let Ok(mut w) = c.try_clone() else { return };
    let mut r = BufReader::new(c);
    let mut authed = st.password.is_none();
    while let Some(args) = read_command(&mut r) {
        {
            let mut p = st.paused.lock().unwrap();
            while *p && !st.stop.load(Ordering::SeqCst) {
                p = st.resumed.wait(p).unwrap();
            }
        }
        if st.stop.load(Ordering::SeqCst) {
            return;
        }
        let reply = answer(st, &args, &mut authed);
        if w.write_all(&reply).is_err() {
            return;
        }
    }
}

fn simple(s: &str) -> Vec<u8> {
    format!("+{s}\r\n").into_bytes()
}

fn error(s: &str) -> Vec<u8> {
    format!("-{s}\r\n").into_bytes()
}

fn int(n: i64) -> Vec<u8> {
    format!(":{n}\r\n").into_bytes()
}

fn bulk(b: &[u8]) -> Vec<u8> {
    let mut out = format!("${}\r\n", b.len()).into_bytes();
    out.extend_from_slice(b);
    out.extend_from_slice(b"\r\n");
    out
}

fn array(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = format!("*{}\r\n", items.len()).into_bytes();
    for i in items {
        out.extend_from_slice(i);
    }
    out
}

fn upper(b: &[u8]) -> String {
    String::from_utf8_lossy(b).to_ascii_uppercase()
}

fn num(b: &[u8]) -> i64 {
    std::str::from_utf8(b)
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

fn answer(st: &State, args: &[Vec<u8>], authed: &mut bool) -> Vec<u8> {
    let Some(cmd) = args.first().map(|c| upper(c)) else {
        return error("ERR empty command");
    };
    if cmd == "AUTH" {
        let pass = args.last().map(|p| String::from_utf8_lossy(p).into_owned());
        if st.password.is_none() || pass == st.password {
            *authed = true;
            return simple("OK");
        }
        return error("WRONGPASS invalid username-password pair or user is disabled.");
    }
    if !*authed {
        return error("NOAUTH Authentication required.");
    }
    let mut ks = st.ks.lock().unwrap();
    match cmd.as_str() {
        "PING" => simple("PONG"),
        "SELECT" | "CLIENT" => simple("OK"),
        "ZCARD" => int(ks.zcard(&args[1]) as i64),
        "GET" => match ks.n.get(&args[1]) {
            Some(n) => bulk(n.to_string().as_bytes()),
            None => b"$-1\r\n".to_vec(),
        },
        "ZSCAN" => {
            let cursor = num(&args[2]).max(0) as usize;
            let count = args
                .iter()
                .position(|a| upper(a) == "COUNT")
                .map_or(10, |i| num(&args[i + 1]).max(1) as usize);
            let mut members: Vec<(Vec<u8>, i64)> =
                ks.z.get(&args[1])
                    .map(|m| m.iter().map(|(k, v)| (k.clone(), *v)).collect())
                    .unwrap_or_default();
            members.sort();
            let page: Vec<Vec<u8>> = members
                .iter()
                .skip(cursor)
                .take(count)
                .flat_map(|(m, s)| [bulk(m), bulk(s.to_string().as_bytes())])
                .collect();
            let next = if cursor + count >= members.len() {
                0
            } else {
                cursor + count
            };
            array(&[bulk(next.to_string().as_bytes()), array(&page)])
        }
        "EVAL" | "EVALSHA" => {
            let body = String::from_utf8_lossy(&args[1]).into_owned();
            let kind = if cmd == "EVAL" {
                st.evals.fetch_add(1, Ordering::SeqCst);
                let Some(kind) = kind_of(&body) else {
                    return error("ERR a script the stand-in does not know");
                };
                let sha =
                    crate::tracker::serve::hex(&akio_crypto::hash::Sha1::digest(body.as_bytes()));
                st.scripts.lock().unwrap().insert(sha, kind);
                kind
            } else {
                st.shas.fetch_add(1, Ordering::SeqCst);
                match st.scripts.lock().unwrap().get(&body) {
                    Some(k) => *k,
                    None => return error("NOSCRIPT No matching script. Please use EVAL."),
                }
            };
            let nkeys = num(&args[2]) as usize;
            let keys = &args[3..3 + nkeys];
            let argv = &args[3 + nkeys..];
            let now = now_ms();
            match kind {
                Kind::Announce => int(ks.announce(keys, argv, now)),
                Kind::Fetch => ks.fetch(keys, argv, now),
                Kind::Expired => {
                    let ex = ks.expired(&keys[0], now, num(&argv[0]) as usize);
                    array(&ex.iter().map(|m| bulk(m)).collect::<Vec<_>>())
                }
                Kind::Drop => int(ks.drop_torrent(keys, &argv[0], now)),
            }
        }
        _ => error(&format!("ERR unknown command '{cmd}'")),
    }
}

/// Which of the store's scripts `src` is.
fn kind_of(src: &str) -> Option<Kind> {
    if src.contains("local function prune") {
        Some(Kind::Announce)
    } else if src.contains("ZRANDMEMBER") {
        Some(Kind::Fetch)
    } else if src.contains("local sc = redis.call('ZSCORE'") {
        Some(Kind::Drop)
    } else if src.contains("return redis.call('ZRANGEBYSCORE'") {
        Some(Kind::Expired)
    } else {
        None
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

impl Keyspace {
    fn zcard(&self, k: &[u8]) -> usize {
        self.z.get(k).map_or(0, HashMap::len)
    }

    fn zscore(&self, k: &[u8], m: &[u8]) -> Option<i64> {
        self.z.get(k)?.get(m).copied()
    }

    fn zadd(&mut self, k: &[u8], score: i64, m: &[u8]) {
        self.z
            .entry(k.to_vec())
            .or_default()
            .insert(m.to_vec(), score);
    }

    /// Redis drops a sorted set or a hash left empty.
    fn zrem(&mut self, k: &[u8], m: &[u8]) {
        if let Some(z) = self.z.get_mut(k) {
            z.remove(m);
            if z.is_empty() {
                self.z.remove(k);
            }
        }
    }

    fn hdel(&mut self, k: &[u8], m: &[u8]) {
        if let Some(h) = self.h.get_mut(k) {
            h.remove(m);
            if h.is_empty() {
                self.h.remove(k);
            }
        }
    }

    fn del(&mut self, k: &[u8]) {
        self.z.remove(k);
        self.h.remove(k);
        self.n.remove(k);
    }

    fn incrby(&mut self, k: &[u8], by: i64) {
        *self.n.entry(k.to_vec()).or_default() += by;
    }

    /// `ZRANGEBYSCORE k -inf max LIMIT 0 limit`.
    fn expired(&self, k: &[u8], max: i64, limit: usize) -> Vec<Vec<u8>> {
        let mut v: Vec<(i64, Vec<u8>)> = self
            .z
            .get(k)
            .map(|z| {
                z.iter()
                    .filter(|(_, s)| **s <= max)
                    .map(|(m, s)| (*s, m.clone()))
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v.into_iter().take(limit).map(|(_, m)| m).collect()
    }

    /// fit's `scriptAnnounce`.
    fn announce(&mut self, k: &[Vec<u8>], a: &[Vec<u8>], now: i64) -> i64 {
        let (idx, s, l, addrs, counts, peers) = (&k[0], &k[1], &k[2], &k[3], &k[4], &k[5]);
        for set in [s, l] {
            let ex = self.expired(set, now, 256);
            for m in &ex {
                self.zrem(set, m);
                self.hdel(addrs, m);
            }
            if !ex.is_empty() {
                self.incrby(peers, -(ex.len() as i64));
            }
        }
        let cleanup = |ks: &mut Keyspace| {
            if ks.zcard(s) + ks.zcard(l) == 0 {
                for key in [s, l, addrs, counts] {
                    ks.del(key);
                }
                ks.zrem(idx, &a[0]);
            }
        };
        let id = &a[1];
        let seeder = a[3] == b"1";
        let (mine, other) = if seeder { (s, l) } else { (l, s) };
        let in_mine = self.zscore(mine, id).is_some();
        let in_other = self.zscore(other, id).is_some();
        if a[4] == b"3" {
            if in_mine || in_other {
                self.zrem(mine, id);
                self.zrem(other, id);
                self.hdel(addrs, id);
                self.incrby(peers, -1);
            }
            cleanup(self);
            return 0;
        }
        let expires = now - num(&a[5]) + num(&a[6]);
        if expires <= now {
            cleanup(self);
            return 0;
        }
        if !in_mine && !in_other {
            if self.zscore(idx, &a[0]).is_none() && self.zcard(idx) as i64 >= num(&a[7]) {
                return 1;
            }
            if (self.zcard(s) + self.zcard(l)) as i64 >= num(&a[8]) {
                cleanup(self);
                return 2;
            }
            if self.n.get(peers.as_slice()).copied().unwrap_or(0) >= num(&a[9]) {
                cleanup(self);
                return 3;
            }
            self.incrby(peers, 1);
        }
        if in_other {
            self.zrem(other, id);
        }
        self.zadd(mine, expires, id);
        self.h
            .entry(addrs.clone())
            .or_default()
            .insert(id.clone(), a[2].clone());
        if a[4] == b"1" && seeder && !in_mine {
            let h = self.h.entry(counts.clone()).or_default();
            let d = num(h
                .get(b"d".as_slice())
                .map_or(b"0".as_slice(), Vec::as_slice));
            h.insert(b"d".to_vec(), (d + 1).to_string().into_bytes());
        }
        if self.zscore(idx, &a[0]).is_none_or(|cur| cur < expires) {
            self.zadd(idx, expires, &a[0]);
        }
        0
    }

    /// fit's `scriptFetch`.
    fn fetch(&self, k: &[Vec<u8>], a: &[Vec<u8>], now: i64) -> Vec<u8> {
        let live = |set: &[u8]| {
            self.z
                .get(set)
                .map_or(0, |z| z.values().filter(|s| **s > now).count())
        };
        let d = self
            .h
            .get(&k[3])
            .and_then(|h| h.get(b"d".as_slice()))
            .map_or(0, |d| num(d));
        let mut out = vec![
            int(now),
            int(live(&k[0]) as i64),
            int(live(&k[1]) as i64),
            int(d),
        ];
        let n = num(&a[0]).max(0) as usize;
        for set in &k[..2] {
            let mut list = Vec::new();
            if n > 0 {
                // ZRANDMEMBER k n WITHSCORES: up to n members, each once, in a random order.
                let mut members: Vec<(&Vec<u8>, &i64)> = self
                    .z
                    .get(set)
                    .map(|z| z.iter().collect())
                    .unwrap_or_default();
                members.truncate(n);
                for (m, score) in members {
                    if *score <= now {
                        continue;
                    }
                    if let Some(addr) = self.h.get(&k[2]).and_then(|h| h.get(m)) {
                        list.push(bulk(m));
                        list.push(bulk(score.to_string().as_bytes()));
                        list.push(bulk(addr));
                    }
                }
            }
            out.push(array(&list));
        }
        array(&out)
    }

    /// fit's `scriptDrop`.
    fn drop_torrent(&mut self, k: &[Vec<u8>], h: &[u8], now: i64) -> i64 {
        if self.zscore(&k[0], h).is_some_and(|sc| sc > now) {
            return 0;
        }
        let n = self.zcard(&k[1]) + self.zcard(&k[2]);
        for key in &k[1..5] {
            self.del(key);
        }
        if n > 0 {
            self.incrby(&k[5], -(n as i64));
        }
        self.zrem(&k[0], h);
        1
    }
}
