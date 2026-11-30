//! The `tidb` source's params (I192b, fit's I185: `sync/tidb`'s `Source`), read with fit's
//! fields, defaults, bounds and checks. The source is `akit-sync-tidb`'s: a snapshot of tables
//! over MySQL's protocol at one TiDB timestamp, then the changes a TiCDC changefeed writes to
//! Kafka, read by the `kafka` source whose params `kafka` holds.

use std::time::Duration;

use super::MysqlConn;
use super::kafka::{self, KafkaSource};
use super::mysql::DEFAULT_MYSQL_TIMEOUT;
use super::transform::env_name;
use super::wasm::{empty as empty_params, params_of as params_or_empty};
use crate::decode::{Decoder, Obj};
use crate::error::join_index;
use crate::json::Node;
use crate::roles::{boolean, count, duration, text_at};

/// TiDB's MySQL port when `address` is left out.
pub const DEFAULT_TIDB_ADDRESS: &str = "127.0.0.1:4000";
/// The user when `username` is left out.
pub const DEFAULT_TIDB_USERNAME: &str = "root";
/// The rows one `SELECT` of the snapshot reads when `page_rows` is left out.
pub const DEFAULT_TIDB_PAGE_ROWS: usize = 1000;
/// The most `page_rows` may be.
pub const MAX_TIDB_PAGE_ROWS: usize = 100_000;

pub(crate) const SYNC_TIDB_SOURCE_FIELDS: &[&str] = &[
    "address",
    "username",
    "password_env",
    "tls",
    "ca_file",
    "cert_file",
    "key_file",
    "server_name",
    "timeout",
    "tables",
    "snapshot",
    "page_rows",
    "protocol",
    "time_zone",
    "kafka",
];

/// The source `tidb`'s params (fit's `synctidb.Source`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TidbSource {
    /// How to reach TiDB's MySQL port, for the snapshot and the tables' schemas (fit's
    /// `connParams`, without `database`, `tls_rsa` and `server_public_key_file`).
    pub conn: MysqlConn,
    /// `tables`: `db.table` each, the snapshot's and those whose changes are kept; every table
    /// the changefeed writes, with no snapshot, when empty.
    pub tables: Vec<String>,
    /// `snapshot`: `initial` when empty, or `never`.
    pub snapshot: String,
    /// `page_rows`: 0 for [`DEFAULT_TIDB_PAGE_ROWS`].
    pub page_rows: usize,
    /// `protocol`: `canal-json` when empty, or `simple`.
    pub protocol: String,
    /// `time_zone`: the changefeed's; UTC when empty. Its form is checked here, the zone loaded
    /// when the source is made.
    pub time_zone: String,
    /// `kafka` (required): where the changefeed writes, the `kafka` source's params, without
    /// `codec`, which `protocol` picks.
    pub kafka: KafkaSource,
}

impl TidbSource {
    /// The connection's params with their defaults: `address` [`DEFAULT_TIDB_ADDRESS`],
    /// `username` [`DEFAULT_TIDB_USERNAME`].
    #[must_use]
    pub fn conn(&self) -> MysqlConn {
        let mut c = self.conn.clone();
        if c.address.is_empty() {
            DEFAULT_TIDB_ADDRESS.clone_into(&mut c.address);
        }
        if c.username.is_empty() {
            DEFAULT_TIDB_USERNAME.clone_into(&mut c.username);
        }
        c
    }

    /// `snapshot`, or its default.
    #[must_use]
    pub fn snapshot(&self) -> &str {
        if self.snapshot.is_empty() {
            "initial"
        } else {
            &self.snapshot
        }
    }

    /// `page_rows`, or its default.
    #[must_use]
    pub fn page_rows(&self) -> usize {
        if self.page_rows == 0 {
            DEFAULT_TIDB_PAGE_ROWS
        } else {
            self.page_rows
        }
    }

    /// Whether `protocol` is TiCDC's simple protocol (else canal-json).
    #[must_use]
    pub fn simple(&self) -> bool {
        self.protocol == "simple"
    }

    /// `timeout`, or its default (60 s).
    #[must_use]
    pub fn timeout(&self) -> Duration {
        if self.conn.timeout.is_zero() {
            DEFAULT_MYSQL_TIMEOUT
        } else {
            self.conn.timeout
        }
    }
}

fn one_of(d: &mut Decoder<'_>, o: &mut Obj<'_>, key: &str, allowed: &[&str]) -> String {
    let Some((v, at)) = text_at(d, o, key) else {
        return String::new();
    };
    if !v.is_empty() && !allowed.contains(&v.as_str()) {
        d.error(
            at,
            &o.at(key),
            format!("{v:?} is not one of {}", allowed.join(", ")),
        );
    }
    v
}

/// The connection's params (fit's `connParams` as the tidb source declares them: `username`
/// not required).
fn conn(d: &mut Decoder<'_>, o: &mut Obj<'_>) -> MysqlConn {
    let mut c = MysqlConn::default();
    for (key, field) in [
        ("address", &mut c.address),
        ("username", &mut c.username),
        ("ca_file", &mut c.ca_file),
        ("cert_file", &mut c.cert_file),
        ("key_file", &mut c.key_file),
        ("server_name", &mut c.server_name),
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
    c.tls = boolean(d, o, "tls");
    c.timeout = duration(d, o, "timeout");
    if !c.tls {
        for (key, v) in [
            ("ca_file", &c.ca_file),
            ("cert_file", &c.cert_file),
            ("key_file", &c.key_file),
            ("server_name", &c.server_name),
        ] {
            if !v.is_empty() {
                let off = o.key_off(key).unwrap_or(o.off);
                d.error(off, &o.at(key), format!("{key} needs tls"));
            }
        }
    }
    if c.cert_file.is_empty() != c.key_file.is_empty() {
        let off = o.key_off("cert_file").unwrap_or(o.off);
        d.error(
            off,
            &o.at("cert_file"),
            "cert_file and key_file go together",
        );
    }
    c
}

/// The source `tidb`'s params.
pub(super) fn source(
    d: &mut Decoder<'_>,
    params: Option<&Node>,
    off: usize,
    pp: &str,
) -> TidbSource {
    let none = empty_params(off);
    let Some(mut o) = d.object(params_or_empty(params, &none), pp) else {
        return TidbSource::default();
    };
    let mut s = TidbSource {
        conn: conn(d, &mut o),
        ..TidbSource::default()
    };
    let tables_off = o.key_off("tables").unwrap_or(o.off);
    if let Some(v) = o.take("tables") {
        let at = o.at("tables");
        for (i, (toff, t)) in d.strings(v, &at).into_iter().enumerate() {
            let ok = t
                .split_once('.')
                .is_some_and(|(db, tb)| !db.is_empty() && !tb.is_empty());
            if !ok || s.tables.contains(&t) {
                d.error(
                    toff,
                    &join_index(&at, i),
                    format!("{t:?} is not db.table, or named twice"),
                );
            }
            s.tables.push(t);
        }
    }
    s.snapshot = one_of(d, &mut o, "snapshot", &["initial", "never"]);
    if s.snapshot() != "never" && s.tables.is_empty() {
        d.error(tables_off, &o.at("tables"), "snapshot initial needs tables");
    }
    s.page_rows = count(
        d,
        &mut o,
        "page_rows",
        i64::try_from(MAX_TIDB_PAGE_ROWS).unwrap_or(i64::MAX),
    );
    s.protocol = one_of(d, &mut o, "protocol", &["canal-json", "simple"]);
    if let Some((tz, at)) = text_at(d, &mut o, "time_zone") {
        if !tz.is_empty() && !crate::channels::zone_name_form(&tz) {
            d.error(
                at,
                &o.at("time_zone"),
                format!("{tz:?} is not a time zone: an IANA name, as Asia/Shanghai, UTC or Local"),
            );
        }
        s.time_zone = tz;
    }
    if let Some(k) = o.require(d, "kafka") {
        let kp = o.at("kafka");
        s.kafka = kafka::source(d, Some(k), k.off, &kp);
        if s.kafka.codec.is_some() {
            d.error(k.off, &format!("{kp}.codec"), "codec is protocol's to pick");
        }
    }
    o.finish(d, SYNC_TIDB_SOURCE_FIELDS, &[]);
    s
}
