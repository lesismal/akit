//! Users (I217, fit's I238): `user_dirs`' homes, each a server of its own on `root/<user>`, and
//! their locks, one table for all the homes, each home's scoped by its name.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use akio_http::{Context, Response, Suspended};
use akio_webdav::{DavPath, LocalFs, Lock, LockError, LockSystem, NewLock, WebDav};

use crate::Settings;

/// The most users a webdav with `user_dirs` serves a home to, for the life of its config, as
/// fit's `maxHomes`: one past them is answered 503.
pub(crate) const MAX_HOMES: usize = 10_000;

/// A user's home and the server of it.
pub(crate) struct Home {
    /// The user's name as first served; another differing only in case is refused.
    user: String,
    dav: WebDav,
}

/// The homes of a webdav with `user_dirs`.
pub(crate) struct Homes {
    pub(crate) root: PathBuf,
    pub(crate) settings: Arc<Settings>,
    /// By the user's name in lower case.
    map: Mutex<HashMap<String, Arc<Home>>>,
}

impl Homes {
    pub(crate) fn new(root: PathBuf, settings: Arc<Settings>) -> Homes {
        Homes {
            root,
            settings,
            map: Mutex::default(),
        }
    }

    fn lookup(&self, key: &str) -> Option<Arc<Home>> {
        self.map
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .cloned()
    }

    /// Serves a request of `user`'s (`None`: no middleware named one).
    pub(crate) fn serve(self: &Arc<Self>, ctx: &mut Context, user: Option<String>) {
        let Some(user) = user.filter(|u| home_name(u)) else {
            ctx.respond(Response::new(403));
            return;
        };
        let key = user.to_lowercase();
        if let Some(h) = self.lookup(&key) {
            serve_home(ctx, &h, &user);
            return;
        }
        // The home is made, or found, on the disk pool, and the request goes on from there.
        let Some(s) = ctx.suspend() else {
            ctx.respond(Response::new(500));
            return;
        };
        let wait = self.settings.wait;
        let dl = Arc::new(Mutex::new(Some(s.deadline(wait, |s| {
            s.resume(|ctx| ctx.respond(busy()));
        }))));
        let job_dl = dl.clone();
        let homes = self.clone();
        let job = Box::new(move || {
            let taken = job_dl.lock().unwrap_or_else(PoisonError::into_inner).take();
            let Some(s) = taken.and_then(akio_http::Deadline::take) else {
                return;
            };
            match homes.open(&user, &key) {
                Ok(h) => s.resume(|ctx| serve_home(ctx, &h, &user)),
                Err((status, why)) => {
                    if status == 503 {
                        homes
                            .settings
                            .share
                            .overloaded
                            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                    akit_observe::warn!(Webdav, "webdav: {why}");
                    let r = if status == 503 {
                        busy()
                    } else {
                        Response::new(status)
                    };
                    s.resume(|ctx| ctx.respond(r));
                }
            }
        });
        if self.settings.pool.try_execute(job).is_err() {
            let taken = dl.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some(s) = taken.and_then(akio_http::Deadline::take) {
                self.settings
                    .share
                    .overloaded
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                refused(s);
            }
        }
    }

    /// Makes `user`'s directory when it is not there yet and returns the home that serves it,
    /// or the status to answer and why. It does I/O: it runs on the disk pool.
    fn open(&self, user: &str, key: &str) -> Result<Arc<Home>, (u16, String)> {
        let dir = self.root.join(user);
        match std::fs::create_dir(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => {
                return Err((500, format!("making the directory of user {user:?}: {e}")));
            }
        }
        match std::fs::symlink_metadata(&dir) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => {
                return Err((
                    500,
                    format!("the directory of user {user:?}: not a directory"),
                ));
            }
            Err(e) => return Err((500, format!("the directory of user {user:?}: {e}"))),
        }
        let fs = LocalFs::new(&dir)
            .map_err(|e| (500, format!("the directory of user {user:?}: {e}")))?;
        let mut map = self.map.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(h) = map.get(key) {
            return Ok(h.clone());
        }
        if map.len() >= MAX_HOMES {
            return Err((
                503,
                format!(
                    "user {user:?}: {MAX_HOMES} users already have a directory, the most a config serves"
                ),
            ));
        }
        let dav = self
            .settings
            .build(fs)
            .read_only(!self.settings.params.may_write(Some(user)));
        // The home's state a config before served, or a new one on the root's locks under the
        // home's name; kept in the share for the next.
        let share = &self.settings.share;
        let mut states = share.homes.lock().unwrap_or_else(PoisonError::into_inner);
        let dav = match states.get(key) {
            Some(state) => dav.with_state(state.clone()),
            None => {
                let home = DavPath::root().join(user).unwrap_or_else(DavPath::root);
                dav.lock_system(Arc::new(Scoped {
                    locks: share.locks.system(),
                    home,
                }))
            }
        };
        states.insert(key.to_owned(), dav.state());
        drop(states);
        let h = Arc::new(Home {
            user: user.to_owned(),
            dav,
        });
        map.insert(key.to_owned(), h.clone());
        Ok(h)
    }
}

fn serve_home(ctx: &mut Context, h: &Home, user: &str) {
    if h.user != user {
        // On macOS and Windows the two would share files with locks apart.
        ctx.respond(Response::new(403));
        return;
    }
    akio_http::Service::call(&h.dav, ctx);
}

/// 503 with `Retry-After`, as fit's `respond`.
fn busy() -> Response {
    Response::new(503).header("retry-after", "1")
}

fn refused(s: Suspended) {
    s.resume(|ctx| ctx.respond(busy()));
}

/// Whether `user` can name a directory of root's on every platform fit runs on, and one the
/// handler does not hide or keep, as fit's `homeName`: not empty, not starting with a dot, no
/// slash, backslash or control character, none of the characters Windows refuses, not ending in a
/// space or a dot, and no device name.
pub(crate) fn home_name(user: &str) -> bool {
    if user.is_empty()
        || user.len() > 255
        || user.starts_with('.')
        || user.contains(['/', '\\', '<', '>', ':', '"', '|', '?', '*'])
        || user.chars().any(|c| c < ' ' || c == '\u{7f}')
        || user.ends_with([' ', '.'])
    {
        return false;
    }
    !device(user)
}

/// Whether Windows opens a device for `name`: one of its reserved names, before any extension
/// and the spaces before it, as `CON`, `nul.txt` or `COM1 .log` (fit's `dotfile.device`).
fn device(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or("").trim_end_matches(' ');
    let up = base.to_ascii_uppercase();
    match up.len() {
        3 => matches!(up.as_str(), "CON" | "PRN" | "AUX" | "NUL"),
        6 | 7 => up == "CONIN$" || up == "CONOUT$",
        _ => {
            let Some(rest) = up.strip_prefix("COM").or_else(|| up.strip_prefix("LPT")) else {
                return false;
            };
            matches!(rest, "\u{b9}" | "\u{b2}" | "\u{b3}")
                || (rest.len() == 1 && rest.bytes().all(|b| b.is_ascii_digit()))
        }
    }
}

/// A home's locks among those of every home: a lock's root is kept with the home's name in
/// front, so that each home reaches its own alone and `max_locks` bounds them all together, as
/// fit's `scopedLocks`.
pub(crate) struct Scoped {
    pub(crate) locks: Arc<dyn LockSystem>,
    pub(crate) home: DavPath,
}

impl Scoped {
    fn full(&self, p: &DavPath) -> DavPath {
        DavPath::root()
            .rebase(p, &self.home)
            .unwrap_or_else(|| self.home.clone())
    }

    /// `l` with the home taken off its root, or `None` when it is another home's.
    fn own(&self, mut l: Lock) -> Option<Lock> {
        l.root = self.home.rebase(&l.root, &DavPath::root())?;
        Some(l)
    }

    fn unscope(&self, e: LockError) -> LockError {
        match e {
            LockError::Locked(p) => {
                LockError::Locked(self.home.rebase(&p, &DavPath::root()).unwrap_or(p))
            }
            LockError::Conflict(l) => match self.own((*l).clone()) {
                Some(o) => LockError::Conflict(Box::new(o)),
                None => LockError::Conflict(l),
            },
            other => other,
        }
    }
}

impl LockSystem for Scoped {
    fn lock(&self, mut new: NewLock) -> Result<Lock, LockError> {
        new.root = self.full(&new.root);
        let l = self.locks.lock(new).map_err(|e| self.unscope(e))?;
        Ok(self.own(l.clone()).unwrap_or(l))
    }

    fn refresh(
        &self,
        token: &str,
        path: &DavPath,
        timeout: Option<Duration>,
    ) -> Result<Option<Lock>, LockError> {
        if self.get(token)?.is_none() {
            return Ok(None);
        }
        let l = self.locks.refresh(token, &self.full(path), timeout)?;
        Ok(l.and_then(|l| self.own(l)))
    }

    fn unlock(&self, token: &str, path: &DavPath) -> Result<bool, LockError> {
        if self.get(token)?.is_none() {
            return Ok(false);
        }
        self.locks.unlock(token, &self.full(path))
    }

    fn get(&self, token: &str) -> Result<Option<Lock>, LockError> {
        Ok(self.locks.get(token)?.and_then(|l| self.own(l)))
    }

    fn covering(&self, path: &DavPath) -> Result<Vec<Lock>, LockError> {
        Ok(self
            .locks
            .covering(&self.full(path))?
            .into_iter()
            .filter_map(|l| self.own(l))
            .collect())
    }

    fn check(&self, path: &DavPath, deep: bool, submitted: &[String]) -> Result<(), LockError> {
        self.locks
            .check(&self.full(path), deep, submitted)
            .map_err(|e| self.unscope(e))
    }

    fn remove_tree(&self, path: &DavPath) -> Result<(), LockError> {
        self.locks.remove_tree(&self.full(path))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use akio_webdav::MemLocks;

    fn p(s: &str) -> DavPath {
        DavPath::parse(s, "").unwrap_or_else(|_| DavPath::root())
    }

    fn new_lock(root: &str) -> NewLock {
        NewLock::new(
            p(root),
            true,
            true,
            None,
            None,
            Some(Duration::from_secs(60)),
        )
    }

    /// fit's TestScopedLocks.
    #[test]
    fn scoped_locks() {
        let ls = Arc::new(MemLocks::default());
        let a = Scoped {
            locks: ls.clone() as Arc<dyn LockSystem>,
            home: p("/a"),
        };
        let b = Scoped {
            locks: ls.clone() as Arc<dyn LockSystem>,
            home: p("/ab"),
        };
        let la = a.lock(new_lock("/")).unwrap();
        let lb = b.lock(new_lock("/x")).unwrap();
        assert_eq!(a.get(&la.token).unwrap().unwrap().root, p("/"));
        assert!(a.get(&lb.token).unwrap().is_none());
        let got = a.covering(&p("/x")).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].token, la.token);
        let got = b.covering(&p("/x")).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].root, p("/x"));
        assert!(
            a.refresh(&lb.token, &p("/x"), Some(Duration::from_secs(3600)))
                .unwrap()
                .is_none()
        );
        assert!(!a.unlock(&lb.token, &p("/x")).unwrap());
        assert_eq!(
            b.refresh(&lb.token, &p("/x"), Some(Duration::from_secs(3600)))
                .unwrap()
                .unwrap()
                .root,
            p("/x")
        );
        assert_eq!(
            a.check(&p("/f"), false, &[]),
            Err(LockError::Locked(p("/")))
        );
        assert!(b.check(&p("/f"), false, &[]).is_ok());
        assert!(a.unlock(&la.token, &p("/")).unwrap());
        assert_eq!(ls.len(), 1);
    }

    #[test]
    fn home_names() {
        for good in ["alice", "a b", "Bob", "x.y", "com10", "conx"] {
            assert!(home_name(good), "{good}");
        }
        for bad in [
            "", ".x", "a:b", "a\\b", "a/b", "trail.", "trail ", "NUL", "con.txt", "COM1", "lpt9.x",
            "CONIN$", "a\u{1}b",
        ] {
            assert!(!home_name(bad), "{bad:?}");
        }
    }
}
