//! The `tdengine` sink's params (I211, fit's I220: `sync/tdengine`), read with fit's fields,
//! defaults, bounds and checks. The connector is `akit-sync-tdengine`'s, which reads the
//! password from its environment variable and the TLS files when it loads (`akit validate`
//! loads it), as fit's `Provision` does.
//!
//! What is left out is kept zero or empty; the methods give fit's defaults for it.

use std::time::Duration;

use super::influxdb::{
    TsdbDeletes, TsdbPrecision, at_of, deletes, mapping, parse_tsdb_template, secret_name, tls, url,
};
use super::transform::one_of;
use super::wasm::{empty as empty_params, params_of as params_or_empty};
use crate::decode::Decoder;
use crate::json::Node;
use crate::roles::{bytes, duration, required, text_at};

/// fit's `DefaultMaxRequestBytes`: the most bytes of one request, 1 MiB (TDengine's
/// `maxSQLLength` by default).
pub const DEFAULT_TD_MAX_REQUEST_BYTES: u64 = 1 << 20;
/// fit's `DefaultTimeColumn`: mode sql's timestamp column.
pub const DEFAULT_TD_TIME_COLUMN: &str = "ts";
/// fit's client's `DefaultTimeout`: one request, from connecting to the end of its answer.
pub const DEFAULT_TD_TIMEOUT: Duration = Duration::from_secs(30);

const SYNC_TD_SINK_FIELDS: &[&str] = &[
    "url",
    "username",
    "password_env",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "timeout",
    "database",
    "mode",
    "measurement",
    "subtable",
    "tags",
    "fields",
    "time_field",
    "time_column",
    "precision",
    "deletes",
    "max_request_bytes",
];

/// How the sink writes rows (`mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TdMode {
    /// `schemaless`, the default: InfluxDB's line protocol to taosAdapter's
    /// `/influxdb/v1/write`.
    #[default]
    Schemaless,
    /// `sql`: `INSERT ... USING` a super table into subtables, on `/rest/sql`.
    Sql,
}

/// The sink `tdengine`'s params (fit's `synctdengine.Sink`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TdengineSink {
    /// `url` (required): taosAdapter's, `http` or `https`, with a host, no query, fragment or
    /// user; without a trailing `/`.
    pub url: String,
    /// `username` (required).
    pub username: String,
    /// `password_env` (required): the variable holding `username`'s password, read when the
    /// sink loads.
    pub password_env: String,
    /// `ca_file`: PEM certificates the server's is checked against, in place of the system's.
    pub ca_file: String,
    /// `cert_file`: a client certificate (PEM), with `key_file`.
    pub cert_file: String,
    /// `key_file`: `cert_file`'s private key (PEM).
    pub key_file: String,
    /// `server_name`: the name the server's certificate must have, and the SNI sent.
    pub server_name: String,
    /// `timeout`: zero for [`DEFAULT_TD_TIMEOUT`].
    pub timeout: Duration,
    /// `database` (required): the database written to.
    pub database: String,
    /// `mode`.
    pub mode: TdMode,
    /// `measurement`: the super table's template; `{namespace}` when empty.
    pub measurement: String,
    /// `subtable`: mode sql's subtable's template; `t_` and an MD5 of the series when empty.
    pub subtable: String,
    /// `tags`: the row's fields that are the subtable's tags.
    pub tags: Vec<String>,
    /// `fields`: the row's fields written as columns; every one but the tags and `time_field`
    /// when empty.
    pub fields: Vec<String>,
    /// `time_field`: the row's field the timestamp is read from; the commit time when empty.
    pub time_field: String,
    /// `time_column`: mode sql's timestamp column; empty for [`DEFAULT_TD_TIME_COLUMN`].
    pub time_column: String,
    /// `precision`: the database's (ns, us or ms); left out it is ms, TDengine's default.
    pub precision: TsdbPrecision,
    /// `deletes`.
    pub deletes: TsdbDeletes,
    /// `max_request_bytes`: 0 for [`DEFAULT_TD_MAX_REQUEST_BYTES`].
    pub max_request_bytes: u64,
}

impl TdengineSink {
    /// `timeout`, or its default.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        if self.timeout.is_zero() {
            DEFAULT_TD_TIMEOUT
        } else {
            self.timeout
        }
    }

    /// `max_request_bytes`, or its default.
    #[must_use]
    pub fn max_request_bytes(&self) -> u64 {
        if self.max_request_bytes == 0 {
            DEFAULT_TD_MAX_REQUEST_BYTES
        } else {
            self.max_request_bytes
        }
    }

    /// `time_column`, or its default.
    #[must_use]
    pub fn time_column(&self) -> &str {
        if self.time_column.is_empty() {
            DEFAULT_TD_TIME_COLUMN
        } else {
            &self.time_column
        }
    }

    /// `measurement`, or its default.
    #[must_use]
    pub fn measurement(&self) -> &str {
        if self.measurement.is_empty() {
            "{namespace}"
        } else {
            &self.measurement
        }
    }
}

/// fit's `checkIdent`: a name a backquote can quote (not empty, no backquote, line break or
/// NUL, 192 bytes at most).
///
/// # Errors
///
/// What the name is not.
pub fn check_td_ident(s: &str) -> Result<(), String> {
    if s.is_empty() || s.contains(['`', '\r', '\n', '\0']) || s.len() > 192 {
        return Err(format!(
            "{s:?} is not a name TDengine takes quoted: empty, too long, or with a backquote or line break"
        ));
    }
    Ok(())
}

/// The sink `tdengine`'s params, with fit's `Provision` checks that need no environment or file.
pub(super) fn sink(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> TdengineSink {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return TdengineSink::default();
    };
    let mut s = TdengineSink {
        url: url(d, &mut o),
        ..TdengineSink::default()
    };
    let (user, user_at) = required(d, &mut o, "username");
    s.username = user;
    if o.has("password_env") {
        s.password_env = secret_name(d, &mut o, "password_env");
    } else {
        let _ = required(d, &mut o, "password_env");
    }
    [s.ca_file, s.cert_file, s.key_file, s.server_name] = tls(d, &mut o);
    s.timeout = duration(d, &mut o, "timeout");
    let (db, db_at) = required(d, &mut o, "database");
    s.database = db;
    s.mode = match one_of(d, &mut o, "mode", &["schemaless", "sql"]) {
        Some(1) => TdMode::Sql,
        _ => TdMode::Schemaless,
    };
    let m = mapping(d, &mut o);
    (s.measurement, s.tags, s.fields, s.time_field) =
        (m.measurement, m.tags, m.fields, m.time_field);
    let subtable_at = text_at(d, &mut o, "subtable").map(|(v, at)| {
        s.subtable = v;
        at
    });
    let time_column_at = text_at(d, &mut o, "time_column").map(|(v, at)| {
        s.time_column = v;
        at
    });
    s.precision = match one_of(d, &mut o, "precision", &["ns", "us", "ms"]) {
        Some(0) => TsdbPrecision::Nanoseconds,
        Some(1) => TsdbPrecision::Microseconds,
        _ => TsdbPrecision::Milliseconds,
    };
    s.deletes = deletes(d, &mut o);
    s.max_request_bytes = bytes(d, &mut o, "max_request_bytes");
    if let Err(e) = check_td_ident(&s.database) {
        d.error(db_at, &o.at("database"), e);
    }
    if let Err(e) = check_td_ident(s.time_column()) {
        d.error(time_column_at.unwrap_or(o.off), &o.at("time_column"), e);
    }
    if s.username.is_empty() || s.username.contains([':', '\r', '\n']) {
        d.error(
            user_at,
            &o.at("username"),
            "a username is not empty, and has no ':' or line breaks",
        );
    }
    match s.mode {
        TdMode::Sql => {
            if !s.subtable.is_empty() {
                if let Err(e) = parse_tsdb_template(&s.subtable) {
                    d.error(subtable_at.unwrap_or(o.off), &o.at("subtable"), e);
                }
            }
        }
        TdMode::Schemaless => {
            if !s.subtable.is_empty() || s.time_column() != DEFAULT_TD_TIME_COLUMN {
                d.error(
                    subtable_at.unwrap_or_else(|| at_of(&o, "time_column")),
                    &o.at("subtable"),
                    "subtable and time_column are mode sql's",
                );
            }
        }
    }
    o.finish(d, SYNC_TD_SINK_FIELDS, &[]);
    s
}
