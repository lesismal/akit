//! The `mongo` source's and sink's params (I189, I190, I190b; fit's I182, I183 and I183b:
//! `sync/mongo`), read with fit's fields, defaults, bounds and checks. The connector itself is
//! `akit-sync-mongo`'s.
//!
//! Both declare one set of connection params first ([`MongoConn`], fit's `ConnParams`). What
//! needs the connection string read, or the environment (the password in `password_env`), or the
//! TLS files, is checked when the module loads (`akit validate` loads it), as fit checks it when
//! it provisions the module. What is left out is kept zero; the methods give fit's defaults.

use std::time::Duration;

use super::wasm::{empty as empty_params, params_of as params_or_empty};
use crate::decode::{Decoder, Obj};
use crate::error::join_index;
use crate::json::Node;
use crate::roles::{boolean, bytes, count, duration, text_at};

/// fit's `DefaultTimeout`: how long a command may take.
pub const DEFAULT_MONGO_TIMEOUT: Duration = Duration::from_secs(60);
/// How long connecting to a server may take (fit's `ConnectTimeout` default).
pub const DEFAULT_MONGO_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The most connections to the primary (fit's `MaxConns` default).
pub const DEFAULT_MONGO_MAX_CONNS: usize = 4;
/// The most `max_conns` may be (fit's schema).
pub const MAX_MONGO_CONNS: usize = 1000;
/// The source's `batch_size` default.
pub const DEFAULT_MONGO_BATCH_SIZE: usize = 1000;
/// The most `batch_size` may be (fit's schema).
pub const MAX_MONGO_BATCH_SIZE: usize = 100_000;
/// The source's `max_await` default.
pub const DEFAULT_MONGO_MAX_AWAIT: Duration = Duration::from_secs(1);
/// The source's `chunk_documents` default.
pub const DEFAULT_MONGO_CHUNK_DOCUMENTS: u64 = 100_000;
/// The sink's `max_request_bytes` default: 8 MiB.
pub const DEFAULT_MONGO_REQUEST_BYTES: u64 = 8 << 20;
/// The most `max_request_bytes` may be (fit's schema): 40 MiB.
pub const MAX_MONGO_REQUEST_BYTES: u64 = 40 << 20;

// The source's and the sink's fields: the connection's (fit's `ConnParams`), then the module's
// own. Whole lists, for the compatibility gate to read (tests/compat/tests/gate.rs).
const SYNC_MONGO_SOURCE_FIELDS: &[&str] = &[
    "uri",
    "hosts",
    "replica_set",
    "username",
    "password_env",
    "auth_source",
    "tls",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "connect_timeout",
    "timeout",
    "max_conns",
    "database",
    "collections",
    "full_document",
    "full_document_before_change",
    "snapshot",
    "batch_size",
    "max_await",
    "chunk_documents",
];
const SYNC_MONGO_SINK_FIELDS: &[&str] = &[
    "uri",
    "hosts",
    "replica_set",
    "username",
    "password_env",
    "auth_source",
    "tls",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "connect_timeout",
    "timeout",
    "max_conns",
    "database",
    "collection",
    "write_concern",
    "journal",
    "write_timeout",
    "max_request_bytes",
];

fn or<T: PartialEq + Default>(v: T, def: T) -> T {
    if v == T::default() { def } else { v }
}

/// How to reach MongoDB, the source's and the sink's alike (fit's `ConnParams`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MongoConn {
    /// `uri`: a `mongodb://` connection string, without a password; `uri` or `hosts`.
    pub uri: String,
    /// `hosts`: host or host:port, in place of `uri`.
    pub hosts: Vec<String>,
    /// `replica_set`: the replica set's name; any set when empty.
    pub replica_set: String,
    /// `username`: the user, in place of one in `uri`.
    pub username: String,
    /// `password_env`: the environment variable holding the user's password.
    pub password_env: String,
    /// `auth_source`: the user's database; `admin` when empty.
    pub auth_source: String,
    /// `tls`: connect over TLS; these params then replace the connection string's TLS options.
    pub tls: bool,
    /// `ca_file`: the CAs the servers' certificates are checked against.
    pub ca_file: String,
    /// `cert_file`: a client certificate (with its key unless `key_file` is set).
    pub cert_file: String,
    /// `key_file`: `cert_file`'s key.
    pub key_file: String,
    /// `server_name`: the name the servers' certificates must have.
    pub server_name: String,
    /// `connect_timeout`: zero for [`DEFAULT_MONGO_CONNECT_TIMEOUT`].
    pub connect_timeout: Duration,
    /// `timeout`: zero for the connection string's `socketTimeoutMS`, else
    /// [`DEFAULT_MONGO_TIMEOUT`].
    pub timeout: Duration,
    /// `max_conns`: 0 for the connection string's `maxPoolSize`, else
    /// [`DEFAULT_MONGO_MAX_CONNS`].
    pub max_conns: usize,
}

/// The source `mongo`'s params (fit's `syncmongo.Source`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MongoSource {
    /// How to reach MongoDB.
    pub conn: MongoConn,
    /// `database`: every database but `admin`, `config` and `local` when empty.
    pub database: String,
    /// `collections`: every collection of `database` when empty.
    pub collections: Vec<String>,
    /// `full_document`: `updateLookup` when empty; `whenAvailable` or `required`.
    pub full_document: String,
    /// `full_document_before_change`: `off` when empty; `whenAvailable` or `required`.
    pub before: String,
    /// `snapshot`: `initial` when empty; `never`.
    pub snapshot: String,
    /// `batch_size`: 0 for [`DEFAULT_MONGO_BATCH_SIZE`].
    pub batch_size: usize,
    /// `max_await`: zero for [`DEFAULT_MONGO_MAX_AWAIT`].
    pub max_await: Duration,
    /// `chunk_documents`: 0 for [`DEFAULT_MONGO_CHUNK_DOCUMENTS`].
    pub chunk_documents: u64,
}

impl MongoSource {
    /// `full_document`, or its default.
    #[must_use]
    pub fn full_document(&self) -> &str {
        if self.full_document.is_empty() {
            "updateLookup"
        } else {
            &self.full_document
        }
    }

    /// `full_document_before_change`, or its default.
    #[must_use]
    pub fn before(&self) -> &str {
        if self.before.is_empty() {
            "off"
        } else {
            &self.before
        }
    }

    /// Whether a pipeline without a checkpoint reads a snapshot first.
    #[must_use]
    pub fn snapshot_initial(&self) -> bool {
        self.snapshot != "never"
    }

    /// `batch_size`, or its default.
    #[must_use]
    pub fn batch_size(&self) -> usize {
        or(self.batch_size, DEFAULT_MONGO_BATCH_SIZE)
    }

    /// `max_await`, or its default.
    #[must_use]
    pub fn max_await(&self) -> Duration {
        or(self.max_await, DEFAULT_MONGO_MAX_AWAIT)
    }

    /// `chunk_documents`, or its default.
    #[must_use]
    pub fn chunk_documents(&self) -> u64 {
        or(self.chunk_documents, DEFAULT_MONGO_CHUNK_DOCUMENTS)
    }
}

/// The sink `mongo`'s params (fit's `syncmongo.Sink`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MongoSink {
    /// How to reach MongoDB.
    pub conn: MongoConn,
    /// `database`: the namespace's part before its first `.` when empty.
    pub database: String,
    /// `collection`: the namespace after its first `.` when empty.
    pub collection: String,
    /// `write_concern`: `w`, as `majority`, a number of 1 or more, or a tag set's name; the
    /// server's default when empty.
    pub write_concern: String,
    /// `journal`: `j: true`.
    pub journal: bool,
    /// `write_timeout`: `wtimeout`; none when zero.
    pub write_timeout: Duration,
    /// `max_request_bytes`: 0 for [`DEFAULT_MONGO_REQUEST_BYTES`].
    pub max_request_bytes: u64,
}

impl MongoSink {
    /// `max_request_bytes`, or its default.
    #[must_use]
    pub fn max_request_bytes(&self) -> u64 {
        or(self.max_request_bytes, DEFAULT_MONGO_REQUEST_BYTES)
    }
}

/// Whether `s` is an environment variable's name (fit's `envName`).
fn env_name(s: &str) -> bool {
    let mut b = s.bytes();
    b.next()
        .is_some_and(|c| c == b'_' || c.is_ascii_alphabetic())
        && b.all(|c| c == b'_' || c.is_ascii_alphanumeric())
}

/// The connection params, from `o`, checked as far as they can be without the connection
/// string read, the environment or the files.
fn conn(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> MongoConn {
    let mut c = MongoConn::default();
    let uri_at = text_at(d, o, "uri");
    if let Some(v) = o.take("hosts") {
        let at = o.at("hosts");
        for (i, (off, h)) in d.strings(v, &at).into_iter().enumerate() {
            if h.trim().is_empty() || h.contains([',', '/', '?', '@']) {
                d.error(
                    off,
                    &join_index(&at, i),
                    format!("{h:?} is not a host or host:port"),
                );
            } else {
                c.hosts.push(h);
            }
        }
    }
    match uri_at {
        Some((u, off)) if !u.is_empty() => {
            if !c.hosts.is_empty() {
                d.error(
                    off,
                    &o.at("uri"),
                    "uri and hosts are each the whole of the servers: set one",
                );
            }
            c.uri = u;
        }
        _ if c.hosts.is_empty() => {
            d.error(o.off, &o.at("uri"), "the servers are needed: uri or hosts");
        }
        _ => {}
    }
    for (key, field) in [
        ("replica_set", &mut c.replica_set),
        ("username", &mut c.username),
        ("auth_source", &mut c.auth_source),
    ] {
        if let Some((s, _)) = text_at(d, o, key) {
            *field = s;
        }
    }
    if let Some((s, off)) = text_at(d, o, "password_env") {
        if !s.is_empty() && !env_name(&s) {
            d.error(
                off,
                &o.at("password_env"),
                format!("{s:?} is not an environment variable's name"),
            );
        }
        c.password_env = s;
    }
    if !c.username.is_empty() && c.password_env.is_empty() {
        d.error(o.off, &o.at("username"), "username needs password_env");
    }
    c.tls = boolean(d, o, "tls");
    for (key, field) in [
        ("ca_file", &mut c.ca_file),
        ("cert_file", &mut c.cert_file),
        ("key_file", &mut c.key_file),
        ("server_name", &mut c.server_name),
    ] {
        if let Some((s, off)) = text_at(d, o, key) {
            if !s.is_empty() && !c.tls {
                d.error(off, &o.at(key), format!("{key} needs tls"));
            }
            *field = s;
        }
    }
    if !c.key_file.is_empty() && c.cert_file.is_empty() {
        d.error(o.off, &o.at("key_file"), "key_file needs cert_file");
    }
    c.connect_timeout = duration(d, o, "connect_timeout");
    c.timeout = duration(d, o, "timeout");
    c.max_conns = count(d, o, "max_conns", as_i64(MAX_MONGO_CONNS));
    c
}

fn as_i64(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// One of `allowed`, or empty when left out.
fn choice(d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str, allowed: &[&str]) -> String {
    match text_at(d, o, key) {
        Some((s, off)) if !s.is_empty() && !allowed.contains(&s.as_str()) => {
            d.error(
                off,
                &o.at(key),
                format!("{s:?} is not one of {}", allowed.join(", ")),
            );
            String::new()
        }
        Some((s, _)) => s,
        None => String::new(),
    }
}

/// The source `mongo`'s params.
pub(super) fn source(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> MongoSource {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return MongoSource::default();
    };
    let mut s = MongoSource {
        conn: conn(d, &mut o),
        ..MongoSource::default()
    };
    if let Some((db, _)) = text_at(d, &mut o, "database") {
        s.database = db;
    }
    if let Some(v) = o.take("collections") {
        let at = o.at("collections");
        for (i, (coff, c)) in d.strings(v, &at).into_iter().enumerate() {
            if c.is_empty() {
                d.error(coff, &join_index(&at, i), "a collection's name is empty");
            } else {
                s.collections.push(c);
            }
        }
        if !s.collections.is_empty() && s.database.is_empty() {
            d.error(v.off, &at, "collections needs database");
        }
    }
    s.full_document = choice(
        d,
        &mut o,
        "full_document",
        &["updateLookup", "whenAvailable", "required"],
    );
    s.before = choice(
        d,
        &mut o,
        "full_document_before_change",
        &["off", "whenAvailable", "required"],
    );
    s.snapshot = choice(d, &mut o, "snapshot", &["initial", "never"]);
    s.batch_size = count(d, &mut o, "batch_size", as_i64(MAX_MONGO_BATCH_SIZE));
    s.max_await = duration(d, &mut o, "max_await");
    s.chunk_documents = bytes(d, &mut o, "chunk_documents");
    o.finish(d, SYNC_MONGO_SOURCE_FIELDS, &[]);
    s
}

/// The sink `mongo`'s params.
pub(super) fn sink(d: &mut Decoder<'_>, params: Option<&Node>, off: usize, pp: &str) -> MongoSink {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return MongoSink::default();
    };
    let mut s = MongoSink {
        conn: conn(d, &mut o),
        ..MongoSink::default()
    };
    if let Some((db, _)) = text_at(d, &mut o, "database") {
        s.database = db;
    }
    if let Some((c, _)) = text_at(d, &mut o, "collection") {
        s.collection = c;
    }
    if let Some((w, woff)) = text_at(d, &mut o, "write_concern") {
        if w.trim() == "0" || w.parse::<i64>().is_ok_and(|n| n < 0) {
            d.error(
                woff,
                &o.at("write_concern"),
                "w: 0 (unacknowledged writes) cannot be checkpointed: majority, 1 or more, or a tag set",
            );
        }
        s.write_concern = w;
    }
    s.journal = boolean(d, &mut o, "journal");
    s.write_timeout = duration(d, &mut o, "write_timeout");
    if let Some(v) = o.take("max_request_bytes") {
        let max = i64::try_from(MAX_MONGO_REQUEST_BYTES).unwrap_or(i64::MAX);
        s.max_request_bytes = d
            .int(v, &o.at("max_request_bytes"), 0, max)
            .and_then(|n| u64::try_from(n).ok())
            .unwrap_or(0);
    }
    o.finish(d, SYNC_MONGO_SINK_FIELDS, &[]);
    s
}
