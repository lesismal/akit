//! The `webdav` handler's params (I216), with fit's checks and messages: a directory served over
//! WebDAV, as fit's `handler/webdav`.

use std::time::Duration;

use crate::decode::{Decoder, Obj};
use crate::json::{Kind, Node};
use crate::model::Dotfiles;

/// fit's default `max_lock_timeout`.
pub const DEFAULT_WEBDAV_MAX_LOCK_TIMEOUT: Duration = Duration::from_secs(3600);
/// fit's default `max_locks` (fib's `DefaultMaxLocks`).
pub const DEFAULT_WEBDAV_MAX_LOCKS: usize = 10_000;
/// fit's default `max_propfind_responses`.
pub const DEFAULT_WEBDAV_MAX_PROPFIND_RESPONSES: usize = 100_000;
/// fit's default `max_xml_bytes`: 1 MiB.
pub const DEFAULT_WEBDAV_MAX_XML_BYTES: u64 = 1 << 20;
/// fit's default `disk_io_timeout`.
pub const DEFAULT_WEBDAV_DISK_IO_TIMEOUT: Duration = Duration::from_secs(30);

/// fit's default `shared_locks.prefix`.
pub const DEFAULT_SHARED_LOCKS_PREFIX: &str = "fit/webdav/";
/// fit's default `shared_locks.request_timeout`.
pub const DEFAULT_SHARED_LOCKS_TIMEOUT: Duration = Duration::from_secs(2);

/// `shared_locks` (I220): a share's locks kept in Redis, for the instances serving one
/// directory to see each other's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedLocks {
    /// `redis`, required.
    pub redis: crate::RedisStorage,
    /// `prefix`: what the keys start with, before the name.
    pub prefix: String,
    /// `name`: which directory's locks these are; empty for the root's absolute path.
    pub name: String,
    /// `request_timeout`.
    pub request_timeout: Duration,
}

impl SharedLocks {
    /// The name of `root`'s locks: `name`, or the root's absolute path without its leading slash.
    #[must_use]
    pub fn name_of<'a>(&'a self, root: &'a str) -> &'a str {
        if self.name.is_empty() {
            root.strip_prefix('/').unwrap_or(root)
        } else {
            &self.name
        }
    }
}

/// The `webdav` handler's params.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebDav {
    /// `root`: the directory served; empty with `library`.
    pub root: String,
    /// `library`: a media library served read-only in `root`'s place (I221).
    pub library: Option<String>,
    /// `prefix` as written, starting with `/`; `None` when left out (the route's).
    pub prefix: Option<String>,
    /// The route's `match.path`, for the prefix left out; filled in by the route.
    pub route_paths: Vec<String>,
    /// `read_only`.
    pub read_only: bool,
    /// `dotfiles`: `allow` by default.
    pub dotfiles: Dotfiles,
    /// `max_upload_bytes`: 0 for no bound of the handler's own.
    pub max_upload_bytes: u64,
    /// `max_lock_timeout`.
    pub max_lock_timeout: Duration,
    /// `max_locks`.
    pub max_locks: usize,
    /// `allow_propfind_infinity`.
    pub allow_propfind_infinity: bool,
    /// `max_propfind_responses`.
    pub max_propfind_responses: usize,
    /// `max_xml_bytes`.
    pub max_xml_bytes: u64,
    /// `disk_io_timeout`.
    pub disk_io_timeout: Duration,
    /// `browse`: true by default.
    pub browse: bool,
    /// `user_dirs`: each user served `root/<user>`.
    pub user_dirs: bool,
    /// `read_only_users`.
    pub read_only_users: Vec<String>,
    /// `write_users`: when not empty, the only users who may write.
    pub write_users: Vec<String>,
    /// `shared_locks`: the locks in Redis rather than in this instance's memory.
    pub shared_locks: Option<SharedLocks>,
}

impl WebDav {
    /// The URL path served under: `prefix`, or the prefix the route's paths share (each with its
    /// `*` and then its trailing slashes taken off, when that comes to the same for all), or
    /// the root (`""`), as fit's `routePrefix`.
    #[must_use]
    pub fn prefix(&self) -> String {
        if let Some(p) = &self.prefix {
            return p.trim_end_matches('/').to_owned();
        }
        route_prefix(&self.route_paths)
    }

    /// Why the route of this webdav wants a middleware that authenticates, as fit's
    /// `AuthenticationAdvised`; `None` when it does not.
    #[must_use]
    pub fn authentication_advised(&self) -> Option<&'static str> {
        if self.library.is_some() {
            return None;
        }
        if self.user_dirs {
            return Some(
                "has user_dirs, which answers 403 every request no middleware authenticated as a user",
            );
        }
        if self.read_only {
            return None;
        }
        if !self.write_users.is_empty() {
            return Some(
                "has write_users, which a request no middleware authenticated is never one of",
            );
        }
        Some("lets anyone who reaches it change the files it serves (read_only would not)")
    }

    /// Whether `user` (`None`: no middleware named one) may change what it is served.
    #[must_use]
    pub fn may_write(&self, user: Option<&str>) -> bool {
        let u = user.unwrap_or("");
        if self.read_only || self.read_only_users.iter().any(|r| r == u) {
            return false;
        }
        if !self.write_users.is_empty() {
            return self.write_users.iter().any(|w| w == u);
        }
        true
    }
}

/// fit's `routePrefix`: the prefix a route's paths share; `""` when they share none.
#[must_use]
pub fn route_prefix(paths: &[String]) -> String {
    let mut prefix: Option<&str> = None;
    for p in paths {
        let p = p.strip_suffix('*').unwrap_or(p).trim_end_matches('/');
        match prefix {
            Some(q) if q != p => return String::new(),
            _ => prefix = Some(p),
        }
    }
    prefix.unwrap_or("").to_owned()
}

/// The fields of a `webdav` handler's params akit reads.
pub(crate) const WEBDAV_FIELDS: &[&str] = &[
    "root",
    "prefix",
    "read_only",
    "dotfiles",
    "max_upload_bytes",
    "max_lock_timeout",
    "max_locks",
    "allow_propfind_infinity",
    "max_propfind_responses",
    "max_xml_bytes",
    "disk_io_timeout",
    "browse",
    "user_dirs",
    "read_only_users",
    "write_users",
    "shared_locks",
    "library",
];
const SHARED_LOCKS_FIELDS: &[&str] = &["redis", "prefix", "name", "request_timeout"];
/// fit's fields of a `webdav` handler that akit refuses as not supported yet.
pub(crate) const WEBDAV_FIT_ONLY: &[&str] = &[];

/// Reads `shared_locks`, with fit's checks.
fn shared_locks(d: &mut Decoder<'_>, n: &Node, path: &str) -> Option<SharedLocks> {
    let mut o = d.object(n, path)?;
    let redis = match o.take("redis") {
        Some(v) => crate::shared_storage::redis(d, v, &o.at("redis")),
        None => {
            d.error(
                n.off,
                &o.at("redis"),
                "required: the Redis the locks are kept in",
            );
            None
        }
    };
    let prefix = o
        .take("prefix")
        .and_then(|v| d.string(v, &o.at("prefix")))
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| DEFAULT_SHARED_LOCKS_PREFIX.to_owned());
    let name = match o.take("name") {
        None => String::new(),
        Some(v) => {
            let p = o.at("name");
            let s = d.string(v, &p).unwrap_or_default();
            if s.contains(['\0', '\r', '\n']) {
                d.error(v.off, &p, "holds a control character");
            }
            s
        }
    };
    let request_timeout = match o.take("request_timeout") {
        None => DEFAULT_SHARED_LOCKS_TIMEOUT,
        Some(v) => {
            let p = o.at("request_timeout");
            match d.duration(v, &p) {
                Some(t) if t.is_zero() => {
                    d.error(v.off, &p, "must be more than 0");
                    DEFAULT_SHARED_LOCKS_TIMEOUT
                }
                Some(t) => t,
                None => DEFAULT_SHARED_LOCKS_TIMEOUT,
            }
        }
    };
    o.finish(d, SHARED_LOCKS_FIELDS, &[]);
    Some(SharedLocks {
        redis: redis?,
        prefix,
        name,
        request_timeout,
    })
}

fn boolean(d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str, default: bool) -> bool {
    let Some(v) = o.take(key) else {
        return default;
    };
    match &v.kind {
        Kind::Bool(b) => *b,
        other => {
            d.error(
                v.off,
                &o.at(key),
                format!("expected a boolean, got {}", other.name()),
            );
            default
        }
    }
}

/// A count of fit's `min:"0"`: the default for 0 or left out.
fn count(d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str, max: i64, default: u64) -> u64 {
    o.take(key)
        .and_then(|v| d.int(v, &o.at(key), 0, max))
        .and_then(|n| u64::try_from(n).ok())
        .filter(|n| *n != 0)
        .unwrap_or(default)
}

/// Reads the `webdav` handler's params, with fit's checks. `module_off` is where the module is
/// named, for a handler with no params.
pub(crate) fn webdav(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    module_off: usize,
    path: &str,
) -> Option<WebDav> {
    let Some(n) = params else {
        d.error(
            module_off,
            &crate::error::join_field(path, "root"),
            "set root, the directory served, or library",
        );
        return None;
    };
    let mut o: Obj<'_> = d.object(n, path)?;
    let root = match o.take("root") {
        Some(v) => d.string(v, &o.at("root")).filter(|s| {
            if s.is_empty() {
                d.error(
                    v.off,
                    &o.at("root"),
                    "set root, the directory served, or library",
                );
            }
            !s.is_empty()
        }),
        None => {
            if !o.has("library") {
                d.error(
                    module_off,
                    &o.at("root"),
                    "set root, the directory served, or library",
                );
            }
            None
        }
    };
    let prefix = o.take("prefix").and_then(|v| {
        let p = o.at("prefix");
        let s = d.string(v, &p)?;
        if s.is_empty() {
            return None;
        }
        if !s.starts_with('/') {
            d.error(v.off, &p, format!("{s:?} does not start with /"));
            return None;
        }
        Some(s)
    });
    let read_only = boolean(d, &mut o, "read_only", false);
    let dotfiles = match o.take("dotfiles") {
        None => Dotfiles::Allow,
        Some(v) => {
            let p = o.at("dotfiles");
            match d.string(v, &p).as_deref() {
                Some("allow") | None => Dotfiles::Allow,
                Some("deny") => Dotfiles::Deny,
                Some(other) => {
                    d.error(
                        v.off,
                        &p,
                        format!("{other:?} is not one of \"allow\", \"deny\""),
                    );
                    Dotfiles::Allow
                }
            }
        }
    };
    let max_upload_bytes = count(d, &mut o, "max_upload_bytes", i64::MAX, 0);
    let max_lock_timeout = match o.take("max_lock_timeout") {
        None => DEFAULT_WEBDAV_MAX_LOCK_TIMEOUT,
        Some(v) => d
            .duration(v, &o.at("max_lock_timeout"))
            .filter(|t| !t.is_zero())
            .unwrap_or(DEFAULT_WEBDAV_MAX_LOCK_TIMEOUT),
    };
    let max_locks = usize::try_from(count(
        d,
        &mut o,
        "max_locks",
        i64::from(i32::MAX),
        DEFAULT_WEBDAV_MAX_LOCKS as u64,
    ))
    .unwrap_or(DEFAULT_WEBDAV_MAX_LOCKS);
    let allow_propfind_infinity = boolean(d, &mut o, "allow_propfind_infinity", false);
    let max_propfind_responses = usize::try_from(count(
        d,
        &mut o,
        "max_propfind_responses",
        i64::from(i32::MAX),
        DEFAULT_WEBDAV_MAX_PROPFIND_RESPONSES as u64,
    ))
    .unwrap_or(DEFAULT_WEBDAV_MAX_PROPFIND_RESPONSES);
    let max_xml_bytes = count(
        d,
        &mut o,
        "max_xml_bytes",
        i64::MAX,
        DEFAULT_WEBDAV_MAX_XML_BYTES,
    );
    let disk_io_timeout = match o.take("disk_io_timeout") {
        None => DEFAULT_WEBDAV_DISK_IO_TIMEOUT,
        Some(v) => {
            let p = o.at("disk_io_timeout");
            match d.duration(v, &p) {
                Some(t) if t.is_zero() => {
                    d.error(v.off, &p, "must be more than 0");
                    DEFAULT_WEBDAV_DISK_IO_TIMEOUT
                }
                Some(t) => t,
                None => DEFAULT_WEBDAV_DISK_IO_TIMEOUT,
            }
        }
    };
    let browse = boolean(d, &mut o, "browse", true);
    let user_dirs = boolean(d, &mut o, "user_dirs", false);
    let users = |d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str| -> Vec<(usize, String)> {
        match o.take(key) {
            None => Vec::new(),
            Some(v) => d.strings(v, &o.at(key)),
        }
    };
    let read_only_users = users(d, &mut o, "read_only_users");
    let write_users = users(d, &mut o, "write_users");
    for (i, (off, u)) in read_only_users.iter().enumerate() {
        if u.is_empty() {
            let p = crate::error::join_index(&o.at("read_only_users"), i);
            d.error(*off, &p, "empty user");
        }
    }
    for (i, (off, u)) in write_users.iter().enumerate() {
        let p = crate::error::join_index(&o.at("write_users"), i);
        if u.is_empty() {
            d.error(*off, &p, "empty user");
        } else if read_only_users.iter().any(|(_, r)| r == u) {
            d.error(*off, &p, format!("{u:?} is in read_only_users too"));
        }
    }
    let shared_locks = o
        .take("shared_locks")
        .and_then(|v| shared_locks(d, v, &o.at("shared_locks")));
    let library = match o.take("library") {
        Some(v) => d.string(v, &o.at("library")).filter(|s| !s.is_empty()),
        None => None,
    };
    if library.is_some() {
        // fit's provisionLibrary: what would write, lock or read the disk does not apply.
        for (key, set) in [
            ("root", root.is_some() || o.key_off("root").is_some()),
            ("user_dirs", user_dirs),
            ("read_only_users", !read_only_users.is_empty()),
            ("write_users", !write_users.is_empty()),
            ("shared_locks", shared_locks.is_some()),
            ("max_upload_bytes", max_upload_bytes != 0),
            ("max_locks", o.key_off("max_locks").is_some()),
            ("max_lock_timeout", o.key_off("max_lock_timeout").is_some()),
            ("disk_io_timeout", o.key_off("disk_io_timeout").is_some()),
        ] {
            if set {
                let off = o.key_off(key).unwrap_or(n.off);
                d.error(
                    off,
                    &o.at(key),
                    "does not apply with library, which is served read-only from the library's own file pool",
                );
            }
        }
    }
    o.finish(d, WEBDAV_FIELDS, WEBDAV_FIT_ONLY);
    let root = match (root, &library) {
        (Some(r), _) => r,
        (None, Some(_)) => String::new(),
        (None, None) => return None,
    };
    Some(WebDav {
        root,
        library,
        prefix,
        route_paths: Vec::new(),
        read_only,
        dotfiles,
        max_upload_bytes,
        max_lock_timeout,
        max_locks,
        allow_propfind_infinity,
        max_propfind_responses,
        max_xml_bytes,
        disk_io_timeout,
        browse,
        user_dirs,
        read_only_users: read_only_users.into_iter().map(|(_, u)| u).collect(),
        write_users: write_users.into_iter().map(|(_, u)| u).collect(),
        shared_locks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_owned()).collect()
    }

    /// fit's TestRoutePrefix.
    #[test]
    fn route_prefixes() {
        for (paths, want) in [
            (vec![], ""),
            (vec!["/*"], ""),
            (vec!["/dav/*"], "/dav"),
            (vec!["/dav", "/dav/*"], "/dav"),
            (vec!["/dav*"], "/dav"),
            (vec!["/a/*", "/b/*"], ""),
        ] {
            assert_eq!(route_prefix(&s(&paths)), want, "{paths:?}");
        }
    }
}
