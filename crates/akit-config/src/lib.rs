#![forbid(unsafe_code)]
#![warn(clippy::unwrap_used)]
//! The akit config model: fit's config (decision 002), read strictly, with every problem
//! reported with its file, line, column and path, as fit reports it.
//!
//! I02 gives the model's first part ([`Config`]: `listeners`, `routes` and the `respond`
//! handler) and the JSON reader: JSON with `//` and `/* */` comments and trailing commas, as fit
//! reads it; an unknown field, a key given twice or a wrong type is an error. A field fit reads
//! and akit does not support yet is refused as "not supported yet", never read and ignored
//! ([`Error::is_not_supported_yet`]). I09 adds listeners' `tls` ([`Tls`]), and I14 `upstreams`
//! ([`Upstream`]): their servers and the limits on the connections to them; I19 their
//! `weights` and `load_balancing` ([`LoadBalancing`]). I16 reads `limits.max_body_bytes`
//! ([`Limits`]), which every listener carries.
//!
//! I23 adds fit's own format, `.conf` ([`from_conf`]), and I24 YAML ([`from_yaml`], decision
//! 005): each read into the same tree as JSON and decoded by the same code, so the model reads
//! all three alike and problems point into the file as written.
//!
//! I73 converts a config between the three, written as fit's `fit adapt` writes it ([`adapt`]).
//!
//! Reading a file blocks: this is control plane code, never called on an I/O thread
//! (rules.md rule 1).

pub mod adapt;
pub mod assistant;
mod auto_https;
mod binds;
pub mod bittorrent;
pub mod channels;
pub mod cluster;
mod conf;
pub mod convert;
mod decode;
pub mod duration;
mod error;
mod fastcgi;
#[cfg(any(test, feature = "fuzzing"))]
#[doc(hidden)]
pub mod fuzzing;
pub mod hardening;
mod json;
pub mod located;
mod log;
pub mod media;
pub mod medialib;
mod model;
mod providers;
mod providers_kv;
pub mod roles;
mod shared_storage;
pub mod sync;
pub mod value;
mod wasm;
mod webdav;
pub mod webrtc;
mod websockify;
mod yaml;

use std::path::{Path, PathBuf};

pub use auto_https::{
    AUTO_HTTP_LISTENER, AUTO_HTTPS_LISTENER, AutoHttps, DEFAULT_HTTP_PORT, DEFAULT_HTTPS_PORT,
    auto_https_name,
};
pub use error::{DEPRECATED, Error, Errors, NOT_SUPPORTED_YET, Warnings};
pub use fastcgi::{
    DEFAULT_FASTCGI_CONNECT_TIMEOUT, DEFAULT_FASTCGI_IDLE_TIMEOUT, DEFAULT_FASTCGI_MAX_CONNS,
    DEFAULT_FASTCGI_MAX_HEADER_BYTES, DEFAULT_FASTCGI_MAX_IDLE_CONNS, DEFAULT_FASTCGI_MAX_PENDING,
    DEFAULT_FASTCGI_RESPONSE_TIMEOUT, DEFAULT_FASTCGI_TIMEOUT, FastCgi, FastCgiAddress, Scan, scan,
};
pub use json::MAX_DEPTH;
pub use log::{
    DEFAULT_ROTATE_MAX_AGE, DEFAULT_ROTATE_MAX_BYTES, DEFAULT_ROTATE_MAX_TOTAL_BYTES, FileOutput,
    LOGGERS, Log, LogLevel, Logger, Rotate, Rotation, is_file_output, output_path, rotation,
    same_rotation, sharing_problems, zone_name,
};
pub use model::CACHE_SHARDS;
pub use model::ModuleRef;
pub use model::{
    ACME_DIRECTORY_LETS_ENCRYPT, ACME_DIRECTORY_LETS_ENCRYPT_STAGING, ACME_DIRECTORY_ZEROSSL,
    ADMIN_TUNNEL_CERT_ADMIN, ADMIN_TUNNEL_CERT_OWN, ADMIN_TUNNEL_CERT_SELF, Access, AccessLevel,
    AccessLog, Acme, Admin, AdminTunnel, BasicAuth, BasicUser, BodyLimit, Cache, CacheDefaults,
    CacheDisk, Certificate, Challenge, CircuitBreaker, ClientAuth, ClientAuthMode, ClientCert,
    Compress, ConcurrencyLimit, Config, Console, ConsoleUser, DEFAULT_ACME_DIRECTORY,
    DEFAULT_ACME_MAX_CONCURRENT, DEFAULT_ACME_REQUEST_TIMEOUT, DEFAULT_ACME_TIMEOUT,
    DEFAULT_ADMIN_ADDRESS, DEFAULT_ADMIN_HISTORY, DEFAULT_ADMIN_MAX_CONFIG_BYTES,
    DEFAULT_ADMIN_MAX_CONNS, DEFAULT_ADMIN_TUNNEL_MAX_CONNS, DEFAULT_BROWSE_MAX_ENTRIES,
    DEFAULT_BUFFER_BYTES, DEFAULT_CACHE_DISK_MAX_BYTES, DEFAULT_CACHE_DISK_MAX_ENTRIES,
    DEFAULT_CACHE_LOCK_TIMEOUT, DEFAULT_CACHE_MAX_BYTES, DEFAULT_CACHE_MAX_ENTRY_BYTES,
    DEFAULT_CACHE_ZONE, DEFAULT_CHECK_INTERVAL, DEFAULT_COMPRESS_MAX_IN_FLIGHT,
    DEFAULT_COMPRESS_MIN_BYTES, DEFAULT_CONNECT_TIMEOUT, DEFAULT_CONSOLE_ADDRESS,
    DEFAULT_CONSOLE_MAX_CONNS, DEFAULT_CONSOLE_MAX_SESSIONS, DEFAULT_CONSOLE_SESSION_LIFETIME,
    DEFAULT_CONSOLE_SESSION_TIMEOUT, DEFAULT_FAIL_TIMEOUT, DEFAULT_FLUSH_INTERVAL,
    DEFAULT_FORWARD_AUTH_TIMEOUT, DEFAULT_HEALTH_INTERVAL, DEFAULT_HEALTH_THRESHOLD,
    DEFAULT_HEALTH_TIMEOUT, DEFAULT_IDLE_TIMEOUT, DEFAULT_JWKS_REFRESH_INTERVAL,
    DEFAULT_MAX_BODY_BYTES, DEFAULT_MAX_CACHE_BYTES, DEFAULT_MAX_CONNS, DEFAULT_MAX_FAILS,
    DEFAULT_MAX_FILE_BYTES, DEFAULT_MAX_IDLE_CONNS, DEFAULT_MAX_PENDING,
    DEFAULT_ON_DEMAND_IDLE_TIMEOUT, DEFAULT_ON_DEMAND_INTERVAL, DEFAULT_ON_DEMAND_MAX_NAMES,
    DEFAULT_ON_DEMAND_RATE, DEFAULT_ON_DEMAND_TIMEOUT, DEFAULT_PROTOCOLS, DEFAULT_RATE_MAX_KEYS,
    DEFAULT_REALM, DEFAULT_RESPONSE_HEADER_TIMEOUT, DEFAULT_RESPONSE_IDLE_TIMEOUT,
    DEFAULT_RESPONSE_TIMEOUT, DEFAULT_SERVICE_IDLE_TIMEOUT, DEFAULT_SERVICE_MAX_CONNS,
    DEFAULT_SERVICE_UDP_IDLE_TIMEOUT, DEFAULT_STICKY_COOKIE_NAME, DEFAULT_TLS_PROTOCOLS,
    DEFAULT_TUNNEL_IDLE_TIMEOUT, DEFAULT_WRITE_STALL_TIMEOUT, Dotfiles, Encoding, Engine,
    ExternalAccountBinding, ForwardAuth, Handler, HeaderOps, Headers, HealthCheck, HealthCheckType,
    Host, JWT_ALGORITHMS, Jwt, Limits, Listener, ListenerProxyProtocol, LoadBalancing, LogFormat,
    MAX_MIRRORED, MAX_WEIGHT, Match, Metrics, Mirror, Network, OnDemand, Protocol, Proxy,
    ProxyVersion, RateKey, RateLimit, Redirect, Respond, Retry, Rewrite, Route, SCHEMA_VERSION,
    Service, Split, Static, StickyCookie, Store, Tls, TlsVersion, TokenFrom, Upstream,
    UpstreamProtocol,
};
pub use model::{
    DEFAULT_FORWARD_CONNECT_TIMEOUT, DEFAULT_FORWARD_IDLE_TIMEOUT, Destination, ForwardProxy,
};
pub use model::{
    DEFAULT_LIMITS_MAX_CONNS, DEFAULT_MAX_HEADER_BYTES, DEFAULT_MAX_PENDING_BYTES,
    DEFAULT_MAX_STREAMED_BODY_BYTES, DEFAULT_MAX_WRITE_QUEUE_BYTES, FALLBACK_MAX_PENDING_BYTES,
    MAX_EVENT_LOOPS, MAX_READ_BUFFER_SIZE, Memory, Scheduling,
};
pub use model::{
    DEFAULT_METRICS_INTERVAL, DEFAULT_TELEMETRY_ENDPOINT, DEFAULT_TELEMETRY_SERVICE_NAME,
    DEFAULT_TELEMETRY_TIMEOUT, DEFAULT_TRACES_INTERVAL, DEFAULT_TRACES_MAX_QUEUE_BYTES,
    MetricsExport, Telemetry, TracesExport, parse_headers,
};
pub use providers::{
    DEFAULT_DOCKER_ENDPOINT, DEFAULT_DOCKER_LABEL_PREFIX, DEFAULT_DOCKER_MAX_CONTAINERS,
    DEFAULT_DOCKER_REFRESH_INTERVAL, DEFAULT_DOCKER_REQUEST_TIMEOUT,
    DEFAULT_KUBERNETES_CONTROLLER_NAME, DEFAULT_KUBERNETES_MAX_OBJECTS,
    DEFAULT_KUBERNETES_REQUEST_TIMEOUT, DockerEndpoint, DockerProvider, KubernetesBackends,
    KubernetesIngress, KubernetesProvider, Provider, ProviderKind,
};
pub use providers_kv::{
    ClientTlsFiles, ConsulConn, ConsulKvProvider, ConsulProvider, DEFAULT_CONSUL_ENDPOINT,
    DEFAULT_CONSUL_MAX_SERVICES, DEFAULT_CONSUL_TAG_PREFIX, DEFAULT_ETCD_ENDPOINT,
    DEFAULT_KV_MAX_KEYS, DEFAULT_KV_PREFIX, DEFAULT_WATCH_REFRESH_INTERVAL,
    DEFAULT_WATCH_REQUEST_TIMEOUT, EtcdProvider,
};
pub use shared_storage::{
    ConsulStorage, DEFAULT_REDIS_ADDRESS, DEFAULT_SHARED_STORAGE_LOCK_TTL,
    DEFAULT_SHARED_STORAGE_PREFIX, DEFAULT_SHARED_STORAGE_TIMEOUT, EtcdStorage,
    MIN_SHARED_STORAGE_LOCK_TTL, RedisStorage, SharedStorage, SharedStorageKind,
};
pub use wasm::{
    DEFAULT_WASM_MAX_BODY_BYTES, DEFAULT_WASM_MAX_MEMORY_BYTES, DEFAULT_WASM_MAX_STREAMS,
    DEFAULT_WASM_QUEUE, DEFAULT_WASM_TIMEOUT, DEFAULT_WASM_WAIT_TIMEOUT, MAX_WASM_INSTANCES,
    MAX_WASM_MAX_BODY_BYTES, MAX_WASM_MAX_STREAMS, MAX_WASM_MEMORY_BYTES, MAX_WASM_QUEUE, Wasm,
    WasmOnError, WasmProperty, WasmResponse,
};
pub use webdav::{
    DEFAULT_SHARED_LOCKS_PREFIX, DEFAULT_SHARED_LOCKS_TIMEOUT, DEFAULT_WEBDAV_DISK_IO_TIMEOUT,
    DEFAULT_WEBDAV_MAX_LOCK_TIMEOUT, DEFAULT_WEBDAV_MAX_LOCKS,
    DEFAULT_WEBDAV_MAX_PROPFIND_RESPONSES, DEFAULT_WEBDAV_MAX_XML_BYTES, SharedLocks, WebDav,
    route_prefix,
};
pub use websockify::{
    DEFAULT_WEBSOCKIFY_CONNECT_TIMEOUT, DEFAULT_WEBSOCKIFY_IDLE_TIMEOUT,
    DEFAULT_WEBSOCKIFY_MAX_CONNS, DEFAULT_WEBSOCKIFY_MAX_FRAME_BYTES,
    DEFAULT_WEBSOCKIFY_TOKEN_PARAM, MAX_WEBSOCKIFY_FRAME_BYTES, Websockify,
};

/// The largest config document read, in bytes: fit's own configs are kilobytes; this bounds
/// what a mistaken path (a log file, a device) can make akit read.
pub const MAX_CONFIG_BYTES: usize = 64 << 20;

/// The most files a config is read from, as fit's.
pub const MAX_CONFIG_FILES: usize = 10_000;

/// One config file: the name its problems give, its format and what it holds.
#[derive(Debug, Clone, Copy)]
pub struct Source<'a> {
    /// The file's name, named in every problem found in it.
    pub name: Option<&'a str>,
    /// Its format.
    pub format: Format,
    /// Its text.
    pub src: &'a str,
}

/// The format a config file is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Format {
    /// JSON, with comments and trailing commas as fit reads it.
    #[default]
    Json,
    /// YAML, as fit reads it (decision 005).
    Yaml,
    /// fit's own format, `.conf` (fit's `docs/reference/fit.md`).
    Conf,
}

impl Format {
    /// The format a file's extension says, as fit picks it: `.conf` is fit's own format,
    /// `.yaml` and `.yml` are YAML, any other file JSON.
    #[must_use]
    pub fn of(path: &Path) -> Format {
        match extension(path).as_deref() {
            Some("conf") => Format::Conf,
            Some("yaml" | "yml") => Format::Yaml,
            _ => Format::Json,
        }
    }
}

/// Reads a config written in JSON. `file`, when given, is named in every problem.
pub fn from_json(src: &str, file: Option<&str>) -> Result<Config, Errors> {
    from_sources(&[Source {
        name: file,
        format: Format::Json,
        src,
    }])
}

/// Reads a config written in YAML. `file`, when given, is named in every problem.
pub fn from_yaml(src: &str, file: Option<&str>) -> Result<Config, Errors> {
    from_sources(&[Source {
        name: file,
        format: Format::Yaml,
        src,
    }])
}

/// Reads a config written in fit's own format, `.conf` (fit's `docs/reference/fit.md`): each
/// directive a field, as its JSON twin has it, with `site`, the shorthands, `def` and `use`;
/// `{$NAME}` is the environment variable's value. `file`, when given, is named in every problem,
/// each at its line and column in the `.conf` text. `include` and `import`, which read other
/// files, are refused as not supported yet: name the files on the command line instead.
pub fn from_conf(src: &str, file: Option<&str>) -> Result<Config, Errors> {
    from_sources(&[Source {
        name: file,
        format: Format::Conf,
        src,
    }])
}

/// Reads a config from several files, each in its format, merged as fit merges a config's files:
/// the lists at the top (`listeners`, `routes`) are joined in the files' order, `schema_version`
/// may be given by each if they agree, and the checks across elements (unique names, routes
/// naming listeners that exist) run on the whole. Every problem names the file it is in, with its line, column and
/// its path in that file.
pub fn from_sources(srcs: &[Source<'_>]) -> Result<Config, Errors> {
    let mut ds: Vec<decode::Decoder<'_>> = srcs
        .iter()
        .map(|s| decode::Decoder::new(s.src, s.name))
        .collect();
    let total: usize = srcs.iter().map(|s| s.src.len()).sum();
    if total > MAX_CONFIG_BYTES {
        if let Some(d) = ds.first_mut() {
            let what = if srcs.len() > 1 {
                "the config's files hold"
            } else {
                "the config is"
            };
            d.error(0, "", format!("{what} more than {MAX_CONFIG_BYTES} bytes"));
        }
        return Err(collect(ds));
    }
    let mut parts = Vec::with_capacity(srcs.len());
    for (i, (s, d)) in srcs.iter().zip(ds.iter_mut()).enumerate() {
        let parsed = match s.format {
            Format::Json => json::parse(s.src),
            Format::Yaml => yaml::parse(s.src),
            Format::Conf => conf::parse(s.src, &|name| std::env::var(name).ok()),
        };
        match parsed {
            Ok(node) => match model::part(d, &node, i) {
                Some(p) => parts.push(p),
                None => {
                    if d.errors.is_empty() {
                        d.error(node.off, "", "the config could not be read");
                    }
                }
            },
            Err(e) => d.error(e.off, "", e.msg),
        }
    }
    if parts.len() < srcs.len() || srcs.is_empty() {
        if ds.iter().all(|d| d.errors.is_empty()) {
            return Err(Errors(vec![Error {
                file: None,
                path: String::new(),
                line: 0,
                col: 0,
                msg: "no config files".into(),
            }]));
        }
        return Err(collect(ds));
    }
    let mut config = model::merge(&mut ds, parts);
    config.warnings = Warnings(ds.iter_mut().flat_map(|d| d.warnings.drain(..)).collect());
    let errs = collect(ds);
    if errs.0.is_empty() {
        Ok(config)
    } else {
        Err(errs)
    }
}

/// Every decoder's problems, file by file.
fn collect(ds: Vec<decode::Decoder<'_>>) -> Errors {
    Errors(ds.into_iter().flat_map(|d| d.errors).collect())
}

/// The config files `paths` name, as fit finds them: each file as it is, and each directory's
/// files ending in `.json`, `.conf`, `.yaml` or `.yml`, in its subdirectories too, in lexical
/// order (files and directories whose names start with a dot left out); a file named twice is
/// read once; at most [`MAX_CONFIG_FILES`].
///
/// # Errors
///
/// A path that cannot be read, a directory with no config files, or too many files.
pub fn config_files<P: AsRef<Path>>(paths: &[P]) -> Result<Vec<PathBuf>, Errors> {
    let mut files: Vec<PathBuf> = Vec::new();
    for p in paths {
        let p = p.as_ref();
        let meta = std::fs::metadata(p).map_err(|e| file_error(p, &e.to_string()))?;
        if meta.is_dir() {
            let before = files.len();
            walk(p, p, &mut files)?;
            if files.len() == before {
                return Err(file_error(
                    p,
                    "no config files in the directory (.conf, .yaml, .yml, .json)",
                ));
            }
        } else {
            add(p, &mut files)?;
        }
    }
    if files.is_empty() {
        return Err(Errors(vec![Error {
            file: None,
            path: String::new(),
            line: 0,
            col: 0,
            msg: "no config files".into(),
        }]));
    }
    Ok(files)
}

const DIR_EXTS: &[&str] = &["conf", "yaml", "yml", "json"];

fn walk(root: &Path, dir: &Path, files: &mut Vec<PathBuf>) -> Result<(), Errors> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| file_error(dir, &e.to_string()))?
        .collect::<Result<_, _>>()
        .map_err(|e| file_error(dir, &e.to_string()))?;
    // Lexical order, as Go's filepath.WalkDir.
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for e in entries {
        let path = e.path();
        if e.file_name().as_encoded_bytes().starts_with(b".") && path != root {
            continue;
        }
        let ty = e
            .file_type()
            .map_err(|err| file_error(&path, &err.to_string()))?;
        // A symbolic link is followed, as WalkDir does for the root only: elsewhere it is
        // read as a file when it ends in one of the extensions.
        if ty.is_dir() {
            walk(root, &path, files)?;
        } else if extension(&path).is_some_and(|x| DIR_EXTS.contains(&x.as_str())) {
            add(&path, files)?;
        }
    }
    Ok(())
}

fn add(p: &Path, files: &mut Vec<PathBuf>) -> Result<(), Errors> {
    // As Go's filepath.Clean, for telling a file named twice: no "." or empty components.
    let clean: PathBuf = p.components().collect();
    if files.contains(&clean) {
        return Ok(());
    }
    if files.len() == MAX_CONFIG_FILES {
        return Err(Errors(vec![Error {
            file: None,
            path: String::new(),
            line: 0,
            col: 0,
            msg: format!("a config is read from at most {MAX_CONFIG_FILES} files"),
        }]));
    }
    files.push(clean);
    Ok(())
}

fn extension(p: &Path) -> Option<String> {
    p.extension()
        .map(|x| x.to_string_lossy().to_ascii_lowercase())
}

fn file_error(p: &Path, msg: &str) -> Errors {
    Errors(vec![Error {
        file: Some(p.display().to_string()),
        path: String::new(),
        line: 0,
        col: 0,
        msg: msg.to_owned(),
    }])
}

/// Reads the config `paths` name ([`config_files`]), merged ([`from_sources`]); at most
/// [`MAX_CONFIG_BYTES`] in all. Each file is read in the format its extension says
/// ([`Format::of`]): fit's own format for `.conf`, YAML for `.yaml` and `.yml`, JSON otherwise.
///
/// # Errors
///
/// Every problem found, each naming its file.
pub fn from_files<P: AsRef<Path>>(paths: &[P]) -> Result<Config, Errors> {
    let files = read_config_files(paths)?;
    from_sources(&sources(&files)?)
}

/// [`from_files`], with the config as one JSON document too ([`value::json_of`]): what the
/// Admin API keeps of a config read from files and answers `GET /config` with.
///
/// # Errors
///
/// Every problem found, each naming its file.
pub fn load_files<P: AsRef<Path>>(paths: &[P]) -> Result<(Config, String), Errors> {
    load_config_files(&read_config_files(paths)?)
}

/// A config file as it was read: its path and its bytes. What the file provider (I29) compares
/// with what it reads at its next look.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigFile {
    /// Its path, as [`config_files`] gives it.
    pub path: String,
    /// What it held.
    pub data: Vec<u8>,
}

/// Reads the files `paths` name ([`config_files`]), at most [`MAX_CONFIG_BYTES`] in all.
///
/// # Errors
///
/// A path that cannot be read, or files past the limit, each naming its file.
pub fn read_config_files<P: AsRef<Path>>(paths: &[P]) -> Result<Vec<ConfigFile>, Errors> {
    let files = config_files(paths)?;
    let mut read = Vec::with_capacity(files.len());
    let mut total: usize = 0;
    for f in &files {
        let data = read_limited(f, MAX_CONFIG_BYTES.saturating_sub(total), files.len() > 1)?;
        total = total.saturating_add(data.len());
        read.push(ConfigFile {
            path: f.display().to_string(),
            data,
        });
    }
    Ok(read)
}

/// Reads the one file `path` as it is, at most [`MAX_CONFIG_BYTES`], following none of the
/// files it may name: a config of another program, as an nginx config or a Caddyfile, that
/// `akit adapt` converts.
///
/// # Errors
///
/// A file that cannot be read, or is past the limit.
pub fn read_config_file(path: &Path) -> Result<ConfigFile, Errors> {
    Ok(ConfigFile {
        path: path.display().to_string(),
        data: read_limited(path, MAX_CONFIG_BYTES, false)?,
    })
}

/// The config `files` hold, as [`load_files`] reads it from them: each file in the format its
/// extension says, merged, with the config as one JSON document too.
///
/// # Errors
///
/// Every problem found, each naming its file; a file that is not UTF-8.
pub fn load_config_files(files: &[ConfigFile]) -> Result<(Config, String), Errors> {
    let srcs = sources(files)?;
    let config = from_sources(&srcs)?;
    Ok((config, value::json_of(&srcs)?))
}

/// The config `files` hold as one JSON document ([`value::json_of`]), each file in the format its
/// extension says, without checking what it says: what `akit run` merges a store's config onto
/// (I93b), checked once merged.
///
/// # Errors
///
/// A file that is not UTF-8 or does not parse, naming it.
pub fn json_of_files(files: &[ConfigFile]) -> Result<String, Errors> {
    value::json_of(&sources(files)?)
}

/// `files` as sources, each in the format its extension says.
fn sources(files: &[ConfigFile]) -> Result<Vec<Source<'_>>, Errors> {
    files
        .iter()
        .map(|f| {
            let path = Path::new(&f.path);
            let src = std::str::from_utf8(&f.data).map_err(|e| not_utf8(path, e.valid_up_to()))?;
            Ok(Source {
                name: Some(&f.path),
                format: Format::of(path),
                src,
            })
        })
        .collect()
}

fn not_utf8(path: &Path, at: usize) -> Errors {
    file_error(path, &format!("the config is not UTF-8 (at byte {at})"))
}

fn read_limited(path: &Path, limit: usize, several: bool) -> Result<Vec<u8>, Errors> {
    use std::io::Read;
    let too_big = || {
        let what = if several {
            "the config's files hold"
        } else {
            "the config is"
        };
        file_error(path, &format!("{what} more than {MAX_CONFIG_BYTES} bytes"))
    };
    let f = std::fs::File::open(path).map_err(|e| file_error(path, &e.to_string()))?;
    let mut bytes = Vec::new();
    let cap = u64::try_from(limit).unwrap_or(u64::MAX).saturating_add(1);
    f.take(cap)
        .read_to_end(&mut bytes)
        .map_err(|e| file_error(path, &e.to_string()))?;
    if bytes.len() > limit {
        return Err(too_big());
    }
    Ok(bytes)
}

/// Reads a JSON config from a file, at most [`MAX_CONFIG_BYTES`] long.
pub fn from_json_file(path: &Path) -> Result<Config, Errors> {
    let data = read_limited(path, MAX_CONFIG_BYTES, false)?;
    let src = String::from_utf8(data).map_err(|e| not_utf8(path, e.utf8_error().valid_up_to()))?;
    from_json(&src, Some(&path.display().to_string()))
}

/// The line and column (1-based) in `src` of the value the error path `path` names
/// (`listeners[0].address`), or of the deepest part of it the text has: for an error found in
/// the JSON a text was converted to, its place in the text (the console's raw editors, I91, as
/// fit's adapter maps errors). `None` when the text does not parse.
#[must_use]
pub fn position_of(src: &Source<'_>, path: &str) -> Option<(u32, u32)> {
    let root = parse_source(src).ok()?;
    Some(json::position(src.src, root.anchor(&dotted(path))))
}

/// `src` parsed, in its format.
fn parse_source(src: &Source<'_>) -> Result<json::Node, json::ParseError> {
    match src.format {
        Format::Json => json::parse(src.src),
        Format::Yaml => yaml::parse(src.src),
        Format::Conf => conf::parse(src.src, &|name| std::env::var(name).ok()),
    }
}

/// An error path from the document's root (`listeners[0].address`) as one below a value
/// ([`json::Node::anchor`]: `.listeners[0].address`).
fn dotted(path: &str) -> String {
    if path.is_empty() || path.starts_with('[') {
        path.to_owned()
    } else {
        format!(".{path}")
    }
}

/// The lists at the top of a config that its files' lists are joined into, in the files' order
/// ([`from_sources`]).
const JOINED: &[&str] = &["listeners", "routes", "upstreams", "services", "providers"];

/// Places each problem in `errs` that has no file or position (one found once the config was
/// read, as it was compiled) in the file of `files` it is about, at its line and column, with
/// its path in that file, as fit reports it: an element of a list the files are joined into
/// (`routes[3]`) in the file it came from, at its index there; any other field in the file
/// that gives it. Within the file it is at the value its path names, or the last one on the way
/// that is there. A problem no file holds (an element added once the files were read, a field
/// none gives) is left as it is.
pub fn place_errors(files: &[ConfigFile], errs: &mut Errors) {
    if errs.0.iter().all(|e| e.file.is_some() || e.line > 0) {
        return;
    }
    let Ok(srcs) = sources(files) else {
        return;
    };
    let roots: Vec<Option<json::Node>> = srcs.iter().map(|s| parse_source(s).ok()).collect();
    let mut line_indices: Vec<Option<json::LineIndex>> = (0..srcs.len()).map(|_| None).collect();
    for e in errs
        .0
        .iter_mut()
        .filter(|e| e.file.is_none() && e.line == 0)
    {
        let Some((i, path)) = file_of(&roots, &e.path) else {
            continue;
        };
        let (Some(Some(root)), Some(src)) = (roots.get(i), srcs.get(i)) else {
            continue;
        };
        let off = root.anchor(&dotted(&path));
        let (line, col) = match line_indices.get_mut(i) {
            Some(slot) => slot
                .get_or_insert_with(|| json::LineIndex::new(src.src))
                .position(src.src, off),
            None => json::position(src.src, off),
        };
        e.file = src.name.map(str::to_owned);
        e.path = path;
        e.line = line;
        e.col = col;
    }
}

/// The file of `roots` that `path` of the merged config is in, and its path in that file.
fn file_of(roots: &[Option<json::Node>], path: &str) -> Option<(usize, String)> {
    fn member<'a>(root: &'a json::Node, key: &str) -> Option<&'a json::Node> {
        match &root.kind {
            json::Kind::Object(ms) => ms.iter().find(|m| m.key == key).map(|m| &m.value),
            _ => None,
        }
    }
    let end = path.find(['.', '[']).unwrap_or(path.len());
    let (key, rest) = path.split_at(end);
    if key.is_empty() {
        return (roots.len() == 1).then(|| (0, path.to_owned()));
    }
    let index = rest
        .strip_prefix('[')
        .and_then(|r| r.split_once(']'))
        .and_then(|(i, r)| Some((i.parse::<usize>().ok()?, r)));
    match index {
        Some((mut i, after)) if JOINED.contains(&key) => {
            for (f, root) in roots.iter().enumerate() {
                let len = match root.as_ref().and_then(|r| member(r, key)).map(|v| &v.kind) {
                    Some(json::Kind::Array(items)) => items.len(),
                    _ => 0,
                };
                if i < len {
                    return Some((f, format!("{key}[{i}]{after}")));
                }
                i = i.saturating_sub(len);
            }
            None
        }
        _ => roots
            .iter()
            .position(|r| r.as_ref().and_then(|r| member(r, key)).is_some())
            .map(|f| (f, path.to_owned())),
    }
}
