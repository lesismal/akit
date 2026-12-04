#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The `webdav` handler (I216), as fit's `handler/webdav`: a directory served over WebDAV
//! (RFC 4918, classes 1 and 2), for Finder, Windows Explorer, davfs2, rclone, Cyberduck and the
//! like to mount, sync and browse. akio-webdav's [`WebDav`] serves; this crate sets it up from
//! fit's params.
//!
//! Nothing of it runs on an akio I/O thread that could wait for the disk (rule 1): every file
//! system call a request makes, its stat, open, read, write, list, rename and remove, runs on a
//! pool bounded in threads and queue, shared by the handlers with the same `disk_io_timeout` (a
//! pool for each timeout, apart from the static handler's, as fit's), and a request the pool has
//! no room for, or has not taken up within `disk_io_timeout`, is answered 503 with
//! `Retry-After`. A `PUT` is written as it arrives into a temporary file beside its target,
//! which replaces it only once the body is whole; the client's reads are held while more than
//! akio-webdav's watermark waits for the disk (rule 8). A `GET` is sent from the open file.
//!
//! The directory is served as akio-webdav's `LocalFs`: no request reaches outside it, by `..` or
//! by a symbolic link that leads out. Names starting with `.~akio-put-`, the temporary files of
//! uploads, are refused with 403 and left out of listings. With `dotfiles` `deny`, a path with a
//! segment that starts with a dot is answered 404, refused as a `COPY` or `MOVE` destination
//! with 403, and left out of `PROPFIND` and listings; `allow`, the default, serves them as other
//! names, since macOS Finder writes `._` and `.DS_Store` files beside the ones it copies.
//!
//! The server is RFC 4918's alone (akio-webdav's `extensions(false)`), as fit's: no access
//! control, versioning or `SEARCH`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use akio_http::{BodyMode, Context, Request, Response};
use akio_pool::{Pool, PoolConfig};
use akio_webdav::{DavPath, LocalFs, WebDav};
use akit_config::Dotfiles;

mod library;
mod redislocks;
mod share;
mod users;

pub use share::{serve_admin, write_metrics};

/// The capability `GET /node` lists when akit serves `/webdav` (fit's).
pub const CAPABILITY: &str = "webdav";
/// The Admin API's prefix of the shares' endpoints.
pub const ADMIN_PREFIX: &str = "/webdav";

/// What this crate adds to akit (I215's `akit_module::Package`, I218): the capability `webdav`
/// in `GET /node`, the shares and their locks at `/webdav`, and the shares' metrics after the
/// rest of `GET /metrics`.
pub const PACKAGE: akit_module::Package = akit_module::Package {
    capabilities: &[CAPABILITY],
    admin: Some(admin),
    ..akit_module::Package::new("akit-webdav")
};

fn admin(
    s: &mut akit_module::AdminSetup<'_>,
) -> Result<Option<Box<dyn akit_module::Running>>, String> {
    s.opts.endpoints.push((ADMIN_PREFIX, Arc::new(serve_admin)));
    if let Some(rest) = s.opts.metrics.take() {
        s.opts.metrics = Some(Arc::new(move |out: &mut Vec<u8>| {
            rest(out);
            write_metrics(out);
        }));
    }
    Ok(None)
}
use akit_runtime::{Handler, HandlerParams, Info, Provision, ProvisionError, Provisioned};

/// The handler modules of this crate, for [`akit_runtime::Registry::new`].
pub static MODULES: &[Info<HandlerParams>] = &[Info::handler(
    "http.handlers.webdav",
    "Serves a directory over WebDAV, for Finder, Windows Explorer, davfs2, rclone and other clients to mount, sync and browse: reads, uploads streamed to disk and replaced whole, collections, copies, moves, properties and locks. Every disk operation runs on a bounded pool, never on an I/O thread.",
    new,
)];

/// The name akio-webdav's `LocalFs` gives an upload's temporary file before its own name: the
/// handler's own names, refused 403.
const TEMP_PREFIX: &str = ".~akio-put-";

/// Work waiting for a worker of a pool, at most, as fit's `fileQueue`.
const FILE_QUEUE: usize = 4096;

/// The handler.
struct Dav {
    serve: Serve,
    params: Arc<akit_config::WebDav>,
    settings: Arc<Settings>,
}

/// How requests are served.
enum Serve {
    /// The root, to all: `rw` to those who may write, `ro` to the rest, on one state.
    Shared { rw: WebDav, ro: WebDav },
    /// Each user their own directory (`user_dirs`).
    Homes(Arc<users::Homes>),
    /// A media library, read-only (`library`).
    Library {
        dav: WebDav,
        fs: Arc<library::LibraryFs>,
    },
}

impl std::fmt::Debug for Dav {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dav")
            .field("root", &self.params.root)
            .finish_non_exhaustive()
    }
}

impl akio_http::Service for Dav {
    fn call(&self, ctx: &mut Context) {
        if own_name(ctx.path()) {
            ctx.respond(Response::new(403));
            return;
        }
        self.settings.share.count(ctx);
        let user = akit_runtime::user_of(ctx);
        match &self.serve {
            Serve::Shared { rw, ro } => {
                if self.params.may_write(user) {
                    rw.call(ctx);
                } else {
                    ro.call(ctx);
                }
            }
            Serve::Homes(h) => {
                let user = user.map(str::to_owned);
                h.serve(ctx, user);
            }
            Serve::Library { dav, fs } => {
                if fs.ready() {
                    dav.call(ctx);
                } else {
                    ctx.respond(
                        Response::with_body(
                            503,
                            "text/plain; charset=utf-8",
                            b"the media library is not loaded, or its first scan has not ended\n"
                                .to_vec(),
                        )
                        .header("retry-after", "1"),
                    );
                }
            }
        }
    }

    fn body_mode(&self, _req: &Request) -> BodyMode {
        // `max_xml_bytes` is always set: akio-webdav streams every body, to bound it.
        BodyMode::Stream
    }
}

impl Handler for Dav {}

/// What every server of a webdav shares: its params, its pool and how to set a server up.
pub(crate) struct Settings {
    pub(crate) params: Arc<akit_config::WebDav>,
    pub(crate) pool: Arc<Pool>,
    pub(crate) wait: Duration,
    /// The root's share: its locks, states and counters, kept across reloads.
    pub(crate) share: Arc<share::Share>,
}

impl Settings {
    /// A server of `fs` with the webdav's settings; its locks and whether it writes are the
    /// caller's to set.
    pub(crate) fn build(&self, fs: LocalFs) -> WebDav {
        self.build_on(fs)
    }

    /// [`build`](Self::build) on any file system.
    pub(crate) fn build_on(&self, fs: impl akio_webdav::FileSystem) -> WebDav {
        let w = &self.params;
        let deny = w.dotfiles == Dotfiles::Deny;
        let mut dav = WebDav::new(fs)
            .extensions(false)
            .prefix(&w.prefix())
            .hide(move |name| name.starts_with(TEMP_PREFIX) || (deny && name.starts_with('.')))
            .listing(w.browse)
            .allow_infinite_depth(w.allow_propfind_infinity)
            .max_propfind_responses(w.max_propfind_responses)
            .max_xml_bytes(w.max_xml_bytes)
            .lock_timeouts(w.max_lock_timeout, w.max_lock_timeout)
            .mime_types(akio_http::files::MimeTypes::system())
            .principal(|ctx| akit_runtime::user_of(ctx).map(str::to_owned))
            .pool(self.pool.clone(), self.wait);
        let st = self.share.clone();
        dav = dav.on_put(move |_, n, e| st.put(n, e.is_some()));
        let st = self.share.clone();
        dav = dav.on_refused(move || {
            st.overloaded
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        });
        if w.max_upload_bytes > 0 {
            dav = dav.max_put_bytes(w.max_upload_bytes);
        }
        dav
    }
}

/// Whether the request path names one of the handler's own files: a segment, decoded, starting
/// with [`TEMP_PREFIX`].
fn own_name(path: &str) -> bool {
    if !path.contains(".~") && !path.contains('%') {
        return false;
    }
    DavPath::parse(path, "").is_ok_and(|p| p.segments().any(|s| s.starts_with(TEMP_PREFIX)))
}

/// The pool the handlers with a `disk_io_timeout` of `timeout` share: a worker a CPU, up to 4 a
/// CPU, at least 16, as fit's `sharedPool`. A pool lives as long as the process, so there is one
/// for each timeout configs have used.
fn shared_pool(timeout: Duration) -> Arc<Pool> {
    static POOLS: OnceLock<Mutex<HashMap<Duration, Arc<Pool>>>> = OnceLock::new();
    let mut pools = POOLS
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    pools
        .entry(timeout)
        .or_insert_with(|| {
            let cpus = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
            let mut c = PoolConfig::default();
            c.min_threads = cpus;
            c.max_threads = cpus.saturating_mul(4).max(16);
            c.queue_capacity = FILE_QUEUE;
            c.name = "akit-webdav".to_owned();
            Pool::new(c)
        })
        .clone()
}

fn new(p: &Provision<'_, HandlerParams>) -> Result<Provisioned<dyn Handler>, ProvisionError> {
    let HandlerParams::WebDav(w) = p.params() else {
        return Err(ProvisionError::new(
            "the webdav handler's params are not webdav's",
        ));
    };
    if let Some(name) = &w.library {
        return new_library(p, w, name);
    }
    // Provisioning runs where the config is compiled, off the I/O threads: the root is looked at
    // once here, as fit's Provision does.
    let root = std::path::absolute(&w.root).map_err(|e| ProvisionError::field("root", e))?;
    let md = std::fs::metadata(&root)
        .map_err(|e| ProvisionError::field("root", akit_runtime::path_error("stat", &root, &e)))?;
    if !md.is_dir() {
        return Err(ProvisionError::field(
            "root",
            format!("{} is not a directory", root.display()),
        ));
    }
    let fs = LocalFs::new(&root).map_err(|e| ProvisionError::field("root", e))?;
    let params = Arc::new(w.clone());
    let pool = shared_pool(w.disk_io_timeout);
    let share = share::take(
        &root.to_string_lossy(),
        w.shared_locks.as_ref(),
        w.max_locks,
        pool.clone(),
        w.disk_io_timeout,
    )
    .map_err(|e| ProvisionError::field("shared_locks", e))?;
    let settings = Arc::new(Settings {
        params: params.clone(),
        pool,
        wait: w.disk_io_timeout,
        share: share.clone(),
    });
    let serve = if w.user_dirs {
        Serve::Homes(Arc::new(users::Homes::new(root, settings.clone())))
    } else {
        // The state of the root a config before served, its locks and dead properties, or a
        // new one on the share's locks.
        let kept = share
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let rw = settings.build(fs).read_only(w.read_only);
        let rw = match kept {
            Some(state) => rw.with_state(state),
            None => match &share.locks {
                share::ShareLocks::Mem(m) => rw.mem_locks(m.clone()),
                share::ShareLocks::Redis(r) => rw.lock_system(r.clone()),
            },
        };
        *share.state.lock().unwrap_or_else(PoisonError::into_inner) = Some(rw.state());
        let fs_ro = LocalFs::new(&root).map_err(|e| ProvisionError::field("root", e))?;
        let ro = settings.build(fs_ro).read_only(true).with_state(rw.state());
        Serve::Shared { rw, ro }
    };
    let held = share.clone();
    Ok(Provisioned::new(Arc::new(Dav {
        serve,
        params,
        settings,
    }) as Arc<dyn Handler>)
    .on_cleanup(move || share::give(&held)))
}

/// A `library` webdav (I221): the library's tree, read-only, its locks a share of its own.
fn new_library(
    p: &Provision<'_, HandlerParams>,
    w: &akit_config::WebDav,
    name: &str,
) -> Result<Provisioned<dyn Handler>, ProvisionError> {
    let key = Arc::new(OnceLock::new());
    let k = Arc::clone(&key);
    p.env().engine().when_set(move |engine| {
        let _ = k.set(akit_media::library::key(engine));
    });
    let fs = Arc::new(library::LibraryFs::new(key, name.to_owned()));
    let params = Arc::new(w.clone());
    let pool = shared_pool(w.disk_io_timeout);
    let share = share::take(
        &format!("library:{name}"),
        None,
        w.max_locks,
        pool.clone(),
        w.disk_io_timeout,
    )
    .map_err(|e| ProvisionError::field("library", e))?;
    let settings = Arc::new(Settings {
        params: params.clone(),
        pool,
        wait: w.disk_io_timeout,
        share: share.clone(),
    });
    let dav = settings.build_on(Arc::clone(&fs)).read_only(true);
    let dav = match &share.locks {
        share::ShareLocks::Mem(m) => dav.mem_locks(m.clone()),
        share::ShareLocks::Redis(r) => dav.lock_system(r.clone()),
    };
    let held = share.clone();
    Ok(Provisioned::new(Arc::new(Dav {
        serve: Serve::Library { dav, fs },
        params,
        settings,
    }) as Arc<dyn Handler>)
    .on_cleanup(move || share::give(&held)))
}

#[doc(hidden)]
/// The jobs the pool of `disk_io_timeout` has run, for tests.
pub fn pool_completed(disk_io_timeout: Duration) -> u64 {
    shared_pool(disk_io_timeout).stats().completed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_names() {
        assert!(own_name("/.~akio-put-a"));
        assert!(own_name("/d/.~akio-put-a/b"));
        assert!(own_name("/d/%2E~akio-put-x"));
        assert!(!own_name("/d/~akio-put-x"));
        assert!(!own_name("/a.~b"));
    }
}
