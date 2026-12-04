//! `shared_locks` (I220, fit's `handler/webdav/redislocks.go`): a share's locks in Redis, an
//! akio-webdav [`LockSystem`] whose every operation is one run of fit's Lua script
//! (`locks.lua`, byte for byte, so akit's and fit's instances on one name share locks), on
//! Redis's clock, so that the instances sharing it agree on what is locked and when a lock
//! expires.
//!
//! Its calls block, within `request_timeout`: akio-webdav makes them where the request's file
//! system work runs, on the disk pool, never on an I/O thread (rule 1). While Redis cannot be
//! reached they fail with [`LockError::Unavailable`], which akio-webdav answers 503 with
//! `Retry-After`; after a failed round trip, operations are refused at once for a second, so a
//! Redis that hangs holds no more than one timeout's worth of the pool's workers.
//!
//! The keys, under `<prefix><name>/`: `locks`, a hash of token to lock (JSON); `roots`, a sorted
//! set of `<root>\0<token>` for lookups by name; `expiries`, a sorted set of token by when it
//! expires (`+inf` for never).

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use akio_webdav::{DavPath, Lock, LockError, LockSystem, NewLock, check_locks, new_token};
use akit_config::SharedLocks;
use akit_config::value::Value;
use akit_tls::{RedisClient, RedisError, RedisReply};

/// fit's lock script.
const SCRIPT: &str = include_str!("locks.lua");

/// How long after a failed round trip lock operations are refused at once.
const BACKOFF: Duration = Duration::from_secs(1);

/// The locks a share keeps in Redis.
pub(crate) struct RedisLocks {
    client: RedisClient,
    sha: String,
    keys: [Vec<u8>; 3],
    timeout: Duration,
    /// `max_locks`, every instance's together; -1 once closed.
    max_locks: AtomicI64,
    /// The live locks as the last operation found them, for the metrics.
    count: AtomicI64,
    /// Until when operations are refused at once, after a failed round trip.
    down_until: Mutex<Option<Instant>>,
}

impl std::fmt::Debug for RedisLocks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RedisLocks").finish_non_exhaustive()
    }
}

fn hex(b: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(b.len().saturating_mul(2));
    for x in b {
        let _ = write!(s, "{x:02x}");
    }
    s
}

fn unavailable(why: impl std::fmt::Display) -> LockError {
    LockError::Unavailable(format!("webdav shared_locks: {why}"))
}

/// What the script keys a name by: no trailing slash but the root's.
fn lock_name(p: &DavPath) -> String {
    let s = p.as_str().trim_end_matches('/');
    if s.is_empty() {
        "/".to_owned()
    } else {
        s.to_owned()
    }
}

/// `d` from now, or as far as the clock goes.
fn later(d: Duration) -> Instant {
    let now = Instant::now();
    now.checked_add(d).unwrap_or(now)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// A number as cjson writes it: an integer, or one in `%.14g`'s exponent form.
#[allow(clippy::cast_possible_truncation)]
fn number(n: &str) -> Option<i64> {
    n.parse::<i64>()
        .ok()
        .or_else(|| n.parse::<f64>().ok().map(|f| f.round() as i64))
}

/// A lock as the script keeps it, decoded.
fn decode_lock(v: &Value) -> Option<Lock> {
    let get = |k: &str| v.get(k);
    let text = |k: &str| match get(k) {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    };
    let num = |k: &str| match get(k) {
        Some(Value::Number(n)) => number(n),
        _ => None,
    };
    let token = text("t")?;
    let root = DavPath::parse(&text("r")?, "").ok()?;
    let deep = num("z").unwrap_or(0) == 0;
    let exclusive = num("s").unwrap_or(0) == 0;
    let owner = text("o").filter(|o| !o.is_empty());
    let principal = text("p").filter(|p| !p.is_empty());
    let d = num("d").unwrap_or(-1);
    let timeout = u64::try_from(d).ok().map(Duration::from_millis);
    let x = num("x").unwrap_or(0);
    // Redis's expiry, reckoned on this instance's clock.
    let expires = (x > 0).then(|| {
        let left = x.saturating_sub(now_ms()).max(0);
        later(Duration::from_millis(u64::try_from(left).unwrap_or(0)))
    });
    Some(Lock::new(
        token, root, deep, exclusive, owner, principal, timeout, expires,
    ))
}

fn json_str(out: &mut String, s: &str) {
    akit_config::value::write_string(out, s);
}

impl RedisLocks {
    /// The locks `s` keeps for `root`. It does not connect; an error is a TLS file that does not
    /// read.
    pub(crate) fn new(s: &SharedLocks, root: &str, max_locks: usize) -> Result<RedisLocks, String> {
        let client = RedisClient::new(&s.redis, s.request_timeout)?;
        let base = format!("{}{}/", s.prefix, s.name_of(root));
        Ok(RedisLocks {
            client,
            sha: hex(&akio_crypto::hash::Sha1::digest(SCRIPT.as_bytes())),
            keys: [
                format!("{base}locks").into_bytes(),
                format!("{base}roots").into_bytes(),
                format!("{base}expiries").into_bytes(),
            ],
            timeout: s.request_timeout,
            max_locks: AtomicI64::new(i64::try_from(max_locks).unwrap_or(i64::MAX)),
            count: AtomicI64::new(0),
            down_until: Mutex::new(None),
        })
    }

    /// Bounds the locks of every instance that shares them, as the latest config has it.
    pub(crate) fn set_max(&self, n: usize) {
        if self.max_locks.load(Ordering::Relaxed) >= 0 {
            self.max_locks
                .store(i64::try_from(n).unwrap_or(i64::MAX), Ordering::Relaxed);
        }
    }

    /// The live locks as the last operation found them, every instance's, with no round trip.
    pub(crate) fn len(&self) -> usize {
        usize::try_from(self.count.load(Ordering::Relaxed)).unwrap_or(0)
    }

    /// Closes the idle connections; the share is gone.
    pub(crate) fn close(&self) {
        self.max_locks.store(-1, Ordering::Relaxed);
        self.client.close();
    }

    /// Runs the script with `op` and `args`: its status and payload.
    fn run(&self, op: &str, args: &[&[u8]]) -> Result<(String, String), LockError> {
        {
            let mut down = self
                .down_until
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            match *down {
                Some(t) if Instant::now() < t => {
                    return Err(unavailable("could not reach Redis a moment ago"));
                }
                Some(_) => *down = None,
                None => {}
            }
        }
        let deadline = later(self.timeout);
        let max = self.max_locks.load(Ordering::Relaxed).max(0).to_string();
        let mut cmd: Vec<&[u8]> = vec![b"EVALSHA", self.sha.as_bytes(), b"3"];
        cmd.extend(self.keys.iter().map(Vec::as_slice));
        cmd.push(op.as_bytes());
        cmd.push(max.as_bytes());
        cmd.extend_from_slice(args);
        let mut r = self.client.run(&cmd, deadline);
        if matches!(&r, Err(RedisError::Answered(e)) if e.starts_with("NOSCRIPT")) {
            if let Some(c) = cmd.get_mut(0) {
                *c = b"EVAL";
            }
            if let Some(c) = cmd.get_mut(1) {
                *c = SCRIPT.as_bytes();
            }
            r = self.client.run(&cmd, deadline);
        }
        match r {
            Ok(v) => self.reply(v),
            Err(RedisError::Answered(e)) => Err(unavailable(e)),
            Err(e) => {
                *self
                    .down_until
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = Some(later(BACKOFF));
                Err(unavailable(e.text()))
            }
        }
    }

    /// The script's reply, `{status, payload, count}`.
    fn reply(&self, v: RedisReply) -> Result<(String, String), LockError> {
        let RedisReply::Array(items) = v else {
            return Err(unavailable("an unexpected reply from the lock script"));
        };
        let text = |r: Option<&RedisReply>| match r {
            Some(RedisReply::Bulk(b)) => String::from_utf8_lossy(b).into_owned(),
            Some(RedisReply::Simple(s)) => s.clone(),
            Some(RedisReply::Int(n)) => n.to_string(),
            _ => String::new(),
        };
        if let Some(RedisReply::Int(n)) = items.get(2) {
            self.count.store(*n, Ordering::Relaxed);
        }
        Ok((text(items.first()), text(items.get(1))))
    }

    fn one(status: &str, payload: &str) -> Result<Option<Lock>, LockError> {
        if status != "ok" {
            return Ok(None);
        }
        let v = akit_config::value::parse(payload)
            .map_err(|_| unavailable("a lock that does not decode"))?;
        decode_lock(&v)
            .map(Some)
            .ok_or_else(|| unavailable("a lock that does not decode"))
    }

    /// The locks at `name` and those covering it, with `deep` those below it too.
    fn lookup(&self, name: &DavPath, deep: bool) -> Result<Vec<Lock>, LockError> {
        let n = lock_name(name);
        let (_, payload) = self.run("lookup", &[n.as_bytes(), if deep { b"1" } else { b"0" }])?;
        // cjson encodes an empty table as an object.
        if payload.is_empty() || payload == "{}" {
            return Ok(Vec::new());
        }
        match akit_config::value::parse(&payload) {
            Ok(Value::Array(items)) => items
                .iter()
                .map(|v| decode_lock(v).ok_or_else(|| unavailable("locks that do not decode")))
                .collect(),
            _ => Err(unavailable("locks that do not decode")),
        }
    }

    /// Every lock, for the Admin API.
    pub(crate) fn list(&self) -> Result<Vec<Lock>, LockError> {
        self.lookup(&DavPath::root(), true)
    }

    /// Removes the lock `token`, wherever it is; whether there was one.
    pub(crate) fn remove(&self, token: &str) -> Result<bool, LockError> {
        let (status, _) = self.run("unlock", &[token.as_bytes()])?;
        Ok(status == "ok")
    }
}

impl LockSystem for RedisLocks {
    fn lock(&self, new: NewLock) -> Result<Lock, LockError> {
        let token = new_token();
        let mut l = String::from("{\"r\":");
        json_str(&mut l, &lock_name(&new.root));
        let d = new
            .timeout
            .map_or(-1, |t| i64::try_from(t.as_millis()).unwrap_or(i64::MAX));
        l.push_str(&format!(
            ",\"z\":{},\"s\":{},\"o\":",
            u8::from(!new.deep),
            u8::from(!new.exclusive)
        ));
        json_str(&mut l, new.owner.as_deref().unwrap_or(""));
        l.push_str(",\"p\":");
        json_str(&mut l, new.principal.as_deref().unwrap_or(""));
        l.push_str(&format!(",\"d\":{d},\"x\":0}}"));
        let (status, _) = self.run("create", &[token.as_bytes(), l.as_bytes()])?;
        match status.as_str() {
            "locked" => {
                // The conflicting lock, for the 423's body.
                let other = self
                    .lookup(&new.root, new.deep)?
                    .into_iter()
                    .find(|o| o.conflicts(&new));
                Err(match other {
                    Some(o) => LockError::Conflict(Box::new(o)),
                    None => LockError::Locked(new.root),
                })
            }
            "full" => Err(LockError::TooManyLocks),
            _ => {
                let expires = new.timeout.map(later);
                Ok(Lock::new(
                    token,
                    new.root,
                    new.deep,
                    new.exclusive,
                    new.owner,
                    new.principal,
                    new.timeout,
                    expires,
                ))
            }
        }
    }

    fn refresh(
        &self,
        token: &str,
        path: &DavPath,
        timeout: Option<Duration>,
    ) -> Result<Option<Lock>, LockError> {
        match self.get(token)? {
            Some(l) if l.covers(path) => {}
            _ => return Ok(None),
        }
        let d = timeout
            .map_or(-1, |t| i64::try_from(t.as_millis()).unwrap_or(i64::MAX))
            .to_string();
        let (status, payload) = self.run("refresh", &[token.as_bytes(), d.as_bytes()])?;
        Self::one(&status, &payload)
    }

    fn unlock(&self, token: &str, path: &DavPath) -> Result<bool, LockError> {
        match self.get(token)? {
            Some(l) if l.covers(path) => self.remove(token),
            _ => Ok(false),
        }
    }

    /// `UNLOCK` has looked the lock up already: one round trip, as fit's `Unlock`.
    fn release(&self, lock: &Lock) -> Result<bool, LockError> {
        self.remove(&lock.token)
    }

    fn get(&self, token: &str) -> Result<Option<Lock>, LockError> {
        let (status, payload) = self.run("get", &[token.as_bytes()])?;
        Self::one(&status, &payload)
    }

    fn covering(&self, path: &DavPath) -> Result<Vec<Lock>, LockError> {
        Ok(self
            .lookup(path, false)?
            .into_iter()
            .filter(|l| l.covers(path))
            .collect())
    }

    fn check(&self, path: &DavPath, deep: bool, submitted: &[String]) -> Result<(), LockError> {
        let locks = self.lookup(path, deep)?;
        check_locks(locks.iter(), path, deep, submitted)
    }

    fn remove_tree(&self, path: &DavPath) -> Result<(), LockError> {
        for l in self.lookup(path, true)? {
            if path.contains(&l.root) {
                self.remove(&l.token)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use akio_webdav::MemLocks;

    fn docker(args: &[&str]) -> Option<String> {
        let out = std::process::Command::new("docker")
            .args(args)
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
    }

    fn p(s: &str) -> DavPath {
        DavPath::parse(s, "").unwrap_or_else(|_| DavPath::root())
    }

    fn new(root: &str, deep: bool, exclusive: bool, user: &str) -> NewLock {
        NewLock::new(
            p(root),
            deep,
            exclusive,
            None,
            Some(user.to_owned()),
            Some(Duration::from_secs(60)),
        )
    }

    fn roots(mut v: Vec<Lock>) -> Vec<(String, bool, bool)> {
        v.sort_by(|a, b| a.root.as_str().cmp(b.root.as_str()));
        v.into_iter()
            .map(|l| (l.root.as_str().to_owned(), l.deep, l.exclusive))
            .collect()
    }

    /// fit's TestLockConformance: the same operations on `MemLocks` and on two instances'
    /// Redis locks in turn, every answer compared; `max_locks` across instances. Needs Docker.
    #[test]
    fn conformance() {
        let Some(id) = docker(&[
            "run",
            "-d",
            "--rm",
            "-p",
            "127.0.0.1::6379",
            "redis:7-alpine",
        ]) else {
            eprintln!("no Docker: skipped");
            return;
        };
        struct Gone(String);
        impl Drop for Gone {
            fn drop(&mut self) {
                let _ = docker(&["rm", "-f", &self.0]);
            }
        }
        let _gone = Gone(id.clone());
        let addr = docker(&["port", &id, "6379/tcp"]).unwrap_or_default();
        let addr = addr.lines().next().unwrap_or_default().trim().to_owned();
        while docker(&["exec", &id, "redis-cli", "ping"]).as_deref() != Some("PONG") {
            std::thread::sleep(Duration::from_millis(100));
        }
        let redis = akit_config::RedisStorage {
            address: addr,
            username: String::new(),
            password_file: String::new(),
            db: 0,
            tls: false,
            tls_files: akit_config::ClientTlsFiles::default(),
        };
        let cfg = SharedLocks {
            redis,
            prefix: "t/".to_owned(),
            name: "n".to_owned(),
            request_timeout: Duration::from_secs(2),
        };
        let r1 = RedisLocks::new(&cfg, "/x", 0).unwrap_or_else(|e| panic!("{e}"));
        let r2 = RedisLocks::new(&cfg, "/x", 0).unwrap_or_else(|e| panic!("{e}"));
        let mem = MemLocks::default();
        let ops: [(&str, bool, bool); 6] = [
            ("/a", true, true),
            ("/a/b", false, false),
            ("/", false, true),
            ("/s", false, false),
            ("/s", false, false),
            ("/s", false, true),
        ];
        for (i, (root, deep, excl)) in ops.iter().enumerate() {
            let sys: &dyn LockSystem = if i % 2 == 0 { &r1 } else { &r2 };
            let m = mem.lock(new(root, *deep, *excl, "u"));
            let r = sys.lock(new(root, *deep, *excl, "u"));
            assert_eq!(
                m.is_ok(),
                r.is_ok(),
                "lock {root} {deep} {excl}: {m:?} {r:?}"
            );
        }
        for path in ["/", "/a", "/a/b/c", "/s", "/t"] {
            assert_eq!(
                roots(mem.covering(&p(path)).unwrap_or_default()),
                roots(r1.covering(&p(path)).unwrap_or_default()),
                "covering {path}"
            );
            for deep in [false, true] {
                let m = mem.check(&p(path), deep, &[]).is_ok();
                let r = r2.check(&p(path), deep, &[]).is_ok();
                assert_eq!(m, r, "check {path} {deep}");
            }
        }
        let locks = r1.list().unwrap_or_default();
        assert_eq!(locks.len(), mem.len());
        let l = locks.first().cloned().unwrap_or_else(|| panic!("no lock"));
        assert_eq!(
            r2.get(&l.token).unwrap_or(None).map(|x| x.token),
            Some(l.token.clone())
        );
        assert!(
            r2.refresh(&l.token, &l.root, None)
                .unwrap_or(None)
                .is_some_and(|x| x.timeout.is_none())
        );
        assert!(r1.unlock(&l.token, &l.root).unwrap_or(false));
        assert!(r2.get(&l.token).unwrap_or(None).is_none());
        // max_locks counts every instance's.
        r1.set_max(r1.list().unwrap_or_default().len());
        assert_eq!(
            r1.lock(new("/z", false, true, "u")),
            Err(LockError::TooManyLocks)
        );
        // Another name's locks are apart.
        let other = SharedLocks {
            name: "m".to_owned(),
            ..cfg
        };
        let r3 = RedisLocks::new(&other, "/x", 0).unwrap_or_else(|e| panic!("{e}"));
        assert!(r3.list().unwrap_or_default().is_empty());
        // Expiry on Redis's clock.
        let mut short = new("/e", false, true, "u");
        short.timeout = Some(Duration::from_millis(1));
        let e = r3.lock(short).unwrap_or_else(|e| panic!("{e}"));
        std::thread::sleep(Duration::from_millis(20));
        assert!(r3.get(&e.token).unwrap_or(None).is_none());
    }
}
