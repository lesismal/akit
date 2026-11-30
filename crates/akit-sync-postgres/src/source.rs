//! The source `postgres` (I185, fit's I178 and its `sync/postgres/source.go`): PostgreSQL's
//! changes through logical replication, a slot read with `pgoutput`.
//!
//! A run is one replication connection (`replication=database`). On it the source checks the
//! server (`wal_level`), the publication and the slot, the published tables' replica identities,
//! and, with `create`, makes a missing publication `FOR TABLE` the `tables` and a missing slot;
//! neither is ever altered or dropped. It then starts the stream (`START_REPLICATION`, protocol
//! 2 with streamed transactions from PostgreSQL 14, protocol 1 on 13 or with `streaming` `off`)
//! from the checkpoint's LSN, and makes pgoutput's messages into records, a transaction at a
//! time ([`pgoutput`]), each column typed by its type's OID ([`values`]).
//!
//! The connection belongs to a thread of the run's own (the pump), never an akio I/O thread: it
//! reads the stream into a bounded queue, and sends the standby status every `status_interval`,
//! at once when the pipeline saves a checkpoint ([`Source::confirm`]) and when the server asks,
//! also while the records wait for room in the pipeline's queue, so that the server never takes
//! a slow sink for a dead client. The source's own thread takes the queue's messages, makes the
//! records and emits them. The slot is told, as flushed, the last checkpoint saved, or, once every
//! transaction handed on is in it, the latest position before which nothing is owed (fit's
//! decision 10), so a quiet table does not hold the WAL of busy ones; the ends of transactions
//! without the pipeline's records, and keepalives between transactions, go on as position-only
//! records (`Run::emit_position`), so its checkpoint follows the WAL too. A pipeline without a
//! checkpoint saves the stream's start before any record (`Run::save_start`), and the slot's lag
//! in bytes is told the pipeline as it is learnt (`Run::report_lag`). A status after a quiet
//! stretch asks the server for a reply, so a server gone silent is found within
//! `status_interval` and the connection's timeout.
//!
//! With `snapshot` `initial` (the default), a pipeline without a checkpoint first reads the
//! tables whole ([`snapshot`]): from a snapshot exported where the stream then starts, in chunks
//! by key, `snapshot_parallel` at once, each reader a thread and a connection of its own; a job
//! reads the same chunks as a [`Chunker`](akit_sync::Chunker).

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use akit_config::sync::{PostgresSource as Conf, split_table};
use akit_observe::logger::{Level, Logger};
use akit_sync::{Chunker, Ctx, LAG_BYTES, Record, Registry, Run, Source, Stopped};
use akit_sync_net::{Net, TlsFiles};

use crate::wire::{
    ChannelBinding, Config, Conn, Error, Lsn, QueryResult, ReplicationMessage, Slot, SlotOptions,
    Snapshot, SslMode, StandbyStatus, System, TlsOptions, quote_identifier, quote_literal,
};

mod pgoutput;
mod snapshot;
mod values;

#[cfg(test)]
mod tests;

use snapshot::{Held, PubTable, SnapshotState, TableInfo, Tables};

/// The module's name.
pub const NAME: &str = "postgres";

/// The most messages the pump holds for the source's thread.
const PIPE_ITEMS: usize = 4096;
/// The most bytes of messages the pump holds for the source's thread (one message larger than
/// it passes alone).
const PIPE_BYTES: usize = 8 << 20;
/// How long a run that ends waits for its pump before it breaks the connection under it.
const PUMP_GRACE: Duration = Duration::from_secs(1);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The position of the end of a transaction, `{"lsn":"X/Y"}`, which `START_REPLICATION`
/// resumes from (fit's).
pub(crate) fn lsn_position(l: Lsn) -> String {
    format!("{{\"lsn\":\"{l}\"}}")
}

/// Reads a position; 0 for none.
pub(crate) fn parse_position(p: Option<&str>) -> Result<Lsn, String> {
    parse_source_position(p).map(|(l, _)| l)
}

/// Reads a position, with the snapshot's progress when it has one (fit's
/// `parseSourcePosition`). A member's name is matched without case, as Go's `json.Unmarshal`
/// matches it, and members unknown are left.
pub(crate) fn parse_source_position(
    p: Option<&str>,
) -> Result<(Lsn, Option<SnapshotState>), String> {
    use akit_config::value::{Value as J, parse};
    let Some(p) = p else {
        return Ok((Lsn(0), None));
    };
    let bad = |e: &str| format!("postgres: the checkpoint {p}: {e}");
    let J::Object(members) = parse(p).map_err(|e| bad(&e.to_string()))? else {
        return Err(bad("not an object"));
    };
    let mut lsn = String::new();
    let mut snap = None;
    for (k, v) in members {
        if k.eq_ignore_ascii_case("lsn") {
            match v {
                J::String(s) => lsn = s,
                J::Null => lsn.clear(),
                _ => return Err(bad("lsn is not a string")),
            }
        } else if k.eq_ignore_ascii_case("snapshot") {
            snap = SnapshotState::of(v).map_err(|e| bad(&e))?;
        }
    }
    let l = Lsn::parse(&lsn).map_err(|e| bad(&e.to_string()))?;
    Ok((l, snap))
}

/// What the source uses of a connection: queries in text ([`Conn`], or the tests' fakes).
pub(crate) trait SqlConn: Send {
    fn server_version(&self) -> u32;
    fn simple_query(&mut self, sql: &str) -> Result<Vec<QueryResult>, Error>;
}

impl SqlConn for Conn {
    fn server_version(&self) -> u32 {
        Conn::server_version(self)
    }

    fn simple_query(&mut self, sql: &str) -> Result<Vec<QueryResult>, Error> {
        Conn::simple_query(self, sql)
    }
}

/// What the source uses of a replication connection: [`Conn`], or the tests' fake.
pub(crate) trait ReplConn: SqlConn {
    fn identify_system(&mut self) -> Result<System, Error>;
    fn create_replication_slot(&mut self, name: &str, o: &SlotOptions) -> Result<Slot, Error>;
    fn start_replication(
        &mut self,
        slot: &str,
        start: Lsn,
        options: &[(&str, &str)],
    ) -> Result<(), Error>;
    fn wait_replication(&mut self, until: Instant) -> Result<bool, Error>;
    fn receive_replication(&mut self) -> Result<ReplicationMessage<'_>, Error>;
    fn send_standby_status(&mut self, s: StandbyStatus) -> Result<(), Error>;
    /// What wakes [`wait_replication`](ReplConn::wait_replication) from another thread.
    fn waker(&self) -> Wake;
}

impl ReplConn for Conn {
    fn identify_system(&mut self) -> Result<System, Error> {
        Conn::identify_system(self)
    }

    fn create_replication_slot(&mut self, name: &str, o: &SlotOptions) -> Result<Slot, Error> {
        Conn::create_replication_slot(self, name, o)
    }

    fn start_replication(
        &mut self,
        slot: &str,
        start: Lsn,
        options: &[(&str, &str)],
    ) -> Result<(), Error> {
        Conn::start_replication(self, slot, start, options)
    }

    fn wait_replication(&mut self, until: Instant) -> Result<bool, Error> {
        Conn::wait_replication(self, until)
    }

    fn receive_replication(&mut self) -> Result<ReplicationMessage<'_>, Error> {
        Conn::receive_replication(self)
    }

    fn send_standby_status(&mut self, s: StandbyStatus) -> Result<(), Error> {
        Conn::send_standby_status(self, s)
    }

    fn waker(&self) -> Wake {
        let w = Conn::waker(self);
        Arc::new(move || w.wake())
    }
}

/// Wakes a waiting thread.
pub(crate) type Wake = Arc<dyn Fn() + Send + Sync>;

/// Makes a run's connection, its waits ended by the context it is given.
pub(crate) type Dialer = Arc<dyn Fn(&Ctx) -> Result<Box<dyn ReplConn>, String> + Send + Sync>;

/// Makes a connection without replication, for the snapshot's queries, its waits ended by the
/// context it is given.
pub(crate) type SqlDialer = Arc<dyn Fn(&Ctx) -> Result<Box<dyn SqlConn>, String> + Send + Sync>;

/// What the source has read and what it may confirm.
#[derive(Debug, Default)]
struct SlotState {
    /// The last checkpoint saved.
    confirmed: Lsn,
    /// The end of the last transaction with records handed on.
    emitted: Lsn,
    /// The latest position before which nothing is owed: every transaction up to it had no
    /// records or was handed on.
    idle: Lsn,
    /// The server's WAL end, as it last said.
    end: Lsn,
    warned: bool,
}

impl SlotState {
    /// The position the slot may be told: the checkpoint, or, once every transaction handed on
    /// is in it, the latest position before which nothing is owed.
    fn flush(&self) -> Lsn {
        if self.confirmed < self.emitted {
            return self.confirmed;
        }
        self.confirmed.max(self.idle)
    }

    fn lag(&self) -> u64 {
        self.end.0.saturating_sub(self.flush().0)
    }
}

/// What the source's runs and its confirms share.
#[derive(Default)]
struct Shared {
    st: Mutex<SlotState>,
    /// Wakes the running pump: a status is due.
    wake: Mutex<Option<Wake>>,
}

impl Shared {
    fn wake(&self) {
        let w = lock(&self.wake).clone();
        if let Some(w) = w {
            w();
        }
    }
}

/// The source `postgres`.
pub struct PgSource {
    db: String,
    slot: String,
    publication: String,
    tables: Vec<(String, String)>,
    create: bool,
    snapshot_never: bool,
    /// `snapshot_parallel`, and `chunk_rows`.
    parallel: usize,
    chunk_rows: i64,
    streaming_off: bool,
    spool_dir: PathBuf,
    status_interval: Duration,
    lag_warning: u64,
    /// The connection's bound on a wait for the server: with `status_interval`, how long the
    /// server may be silent though asked for a reply.
    timeout: Duration,
    dial: Dialer,
    dial_sql: SqlDialer,
    sh: Arc<Shared>,
    /// A snapshot's exporter kept from a run that failed, for the next (fit's `held`), and how
    /// long it is kept.
    held: Arc<Held>,
    hold_for: Duration,
    /// The tables a job reads, kept for its chunks (fit's `tables`).
    job_tables: Mutex<Option<Arc<Tables>>>,
}

impl Drop for PgSource {
    fn drop(&mut self) {
        self.drop_held();
    }
}

impl std::fmt::Debug for PgSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PgSource")
            .field("slot", &self.slot)
            .field("publication", &self.publication)
            .finish_non_exhaustive()
    }
}

/// The connection's config of the source's params, the password and the TLS files read now.
fn wire_config(c: &Conf) -> Result<Config, String> {
    let k = &c.conn;
    let mut cfg = Config {
        address: k.address().to_owned(),
        user: k.user.clone(),
        database: k.database.clone(),
        ssl_mode: SslMode::parse(k.sslmode()).map_err(|e| e.to_string())?,
        channel_binding: ChannelBinding::parse(k.channel_binding()).map_err(|e| e.to_string())?,
        replication: true,
        application_name: "akit-sync".into(),
        params: [
            ("DateStyle", "ISO"),
            ("TimeZone", "UTC"),
            ("extra_float_digits", "3"),
            ("bytea_output", "hex"),
            ("IntervalStyle", "postgres"),
        ]
        .iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect(),
        connect_timeout: c.connect_timeout(),
        ..Config::default()
    };
    if !k.password_env.is_empty() {
        cfg.password = std::env::var(&k.password_env).unwrap_or_default();
        if cfg.password.is_empty() {
            return Err(format!(
                "password_env: the environment variable {} is not set, or empty",
                k.password_env
            ));
        }
    }
    if cfg.ssl_mode != SslMode::Disable {
        let ca = TlsOptions::from_files(&TlsFiles {
            ca_file: k.ca_file.clone(),
            ..TlsFiles::default()
        })
        .map_err(|e| format!("ca_file: {e}"))?;
        let cert = TlsOptions::from_files(&TlsFiles {
            cert_file: k.cert_file.clone(),
            key_file: k.key_file.clone(),
            ..TlsFiles::default()
        })
        .map_err(|e| format!("cert_file: {e}"))?;
        cfg.tls = TlsOptions {
            roots: ca.roots,
            client_cert: cert.client_cert,
            server_name: k.server_name.clone(),
        };
    }
    Ok(cfg)
}

impl PgSource {
    /// The source of its params, its connections dialled with the registry's engine (one of its
    /// own when the registry has none). The password's variable, the TLS files and `spool_dir`
    /// are read now; nothing is sent until it runs.
    ///
    /// # Errors
    ///
    /// The password's variable not set, a TLS file that cannot be read, `spool_dir` not a
    /// directory.
    pub fn new(c: &Conf, reg: &Registry) -> Result<PgSource, String> {
        let cfg = wire_config(c)?;
        let reg = reg.clone();
        let net: Arc<Mutex<Option<Net>>> = Arc::default();
        let net_of = move || -> Result<Net, String> {
            let mut g = lock(&net);
            match &*g {
                Some(n) => Ok(n.clone()),
                None => {
                    let n = Net::of(&reg)?;
                    *g = Some(n.clone());
                    Ok(n)
                }
            }
        };
        let net_of = Arc::new(net_of);
        let (n2, cfg2) = (Arc::clone(&net_of), cfg.clone());
        let dial: Dialer = Arc::new(move |ctx: &Ctx| {
            Conn::connect(&n2()?, ctx, cfg2.clone())
                .map(|c| Box::new(c) as Box<dyn ReplConn>)
                .map_err(|e| e.to_string())
        });
        // The snapshot's connections drop replication from the same config.
        let sql_cfg = Config {
            replication: false,
            ..cfg
        };
        let dial_sql: SqlDialer = Arc::new(move |ctx: &Ctx| {
            Conn::connect(&net_of()?, ctx, sql_cfg.clone())
                .map(|c| Box::new(c) as Box<dyn SqlConn>)
                .map_err(|e| e.to_string())
        });
        PgSource::with_dials(c, dial, dial_sql)
    }

    /// The source, its connections made by `dial`, and none for the snapshot.
    #[cfg(test)]
    pub(crate) fn with_dial(c: &Conf, dial: Dialer) -> Result<PgSource, String> {
        let none: SqlDialer = Arc::new(|_: &Ctx| Err("postgres: no SQL connection here".into()));
        PgSource::with_dials(c, dial, none)
    }

    /// The source, its replication connections made by `dial` and the snapshot's by
    /// `dial_sql`.
    pub(crate) fn with_dials(
        c: &Conf,
        dial: Dialer,
        dial_sql: SqlDialer,
    ) -> Result<PgSource, String> {
        if !c.spool_dir.is_empty() && !std::fs::metadata(&c.spool_dir).is_ok_and(|m| m.is_dir()) {
            return Err(format!("spool_dir: {:?} is not a directory", c.spool_dir));
        }
        Ok(PgSource {
            db: c.conn.database.clone(),
            slot: c.slot.clone(),
            publication: c.publication.clone(),
            tables: c.table_names(),
            create: c.create,
            snapshot_never: c.snapshot_never(),
            parallel: c.snapshot_parallel(),
            chunk_rows: c.chunk_rows(),
            streaming_off: c.streaming_off(),
            spool_dir: if c.spool_dir.is_empty() {
                std::env::temp_dir()
            } else {
                PathBuf::from(&c.spool_dir)
            },
            status_interval: c.status_interval(),
            lag_warning: c.lag_warning(),
            timeout: crate::wire::DEFAULT_TIMEOUT,
            dial,
            dial_sql,
            sh: Arc::new(Shared::default()),
            held: Arc::default(),
            hold_for: snapshot::HOLD_FOR,
            job_tables: Mutex::new(None),
        })
    }

    /// The WAL, in bytes, between the server's end and what the slot was last told it may let go
    /// (fit's `Source.Lag`, for the metrics of I196).
    #[must_use]
    pub fn lag(&self) -> u64 {
        lock(&self.sh.st).lag()
    }

    /// Connects and checks what a run would need, creating nothing (fit's `Test`, which I195b's
    /// connection tests call): `wal_level`, the publication and its tables' replica identities,
    /// and the slot.
    ///
    /// # Errors
    ///
    /// What a run would fail with.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let mut c = (self.dial)(ctx)?;
        self.prepare(&mut *c, false, false).map(|_| ())
    }
}

/// What [`PgSource::prepare`] finds.
#[derive(Debug, Default)]
struct Setup {
    /// The published tables' primary keys.
    pk: HashMap<String, Vec<String>>,
    /// The published tables found in the catalog, as the snapshot reads them, by name.
    tables: Tables,
    /// The publication's column lists and row filters (15+).
    pubs: HashMap<String, PubTable>,
    /// The slot made, when it was made, with the snapshot it exported when asked to.
    slot: Option<Slot>,
    /// Where the slot's stream starts: the slot's confirmed position, or the consistent point
    /// of the slot made; 0 when unknown.
    start: Lsn,
}

/// Runs one statement: its rows as text.
fn query<C: SqlConn + ?Sized>(c: &mut C, sql: &str) -> Result<Vec<Vec<Option<Vec<u8>>>>, String> {
    let res = c.simple_query(sql).map_err(|e| e.to_string())?;
    Ok(res.into_iter().next().map(|r| r.rows).unwrap_or_default())
}

/// A column of a row as text; "" for NULL or none.
fn text(row: &[Option<Vec<u8>>], i: usize) -> String {
    row.get(i)
        .and_then(Option::as_deref)
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default()
}

/// A JSON array of names (`json_agg`'s), `None` for NULL.
fn names(row: &[Option<Vec<u8>>], i: usize, what: &str, ns: &str) -> Result<Vec<String>, String> {
    use akit_config::value::{Value as J, parse};
    let Some(b) = row.get(i).and_then(Option::as_deref) else {
        return Ok(Vec::new());
    };
    let bad = |e: &str| format!("postgres: the {what} of {ns}: {e}");
    let s = std::str::from_utf8(b).map_err(|e| bad(&e.to_string()))?;
    match parse(s).map_err(|e| bad(&e.to_string()))? {
        J::Array(a) => a
            .into_iter()
            .map(|v| match v {
                J::String(s) => Ok(s),
                _ => Err(bad("not a name")),
            })
            .collect(),
        J::Null => Ok(Vec::new()),
        _ => Err(bad("not an array")),
    }
}

impl PgSource {
    /// Checks the server, the publication and the slot, and, when `may_create` and `create`,
    /// makes those missing; a slot made exports its snapshot when `export` is set.
    fn prepare(
        &self,
        c: &mut dyn ReplConn,
        may_create: bool,
        export: bool,
    ) -> Result<Setup, String> {
        let rows = query(c, "SHOW wal_level")?;
        let level = match rows.first() {
            Some(r) if rows.len() == 1 && r.len() == 1 => text(r, 0),
            _ => String::new(),
        };
        if level != "logical" {
            return Err(
                "postgres: wal_level is not logical: set wal_level = logical and restart the server"
                    .into(),
            );
        }
        let mut st = self.publication(c, may_create, false)?;
        let rows = query(
            c,
            &format!(
                "SELECT plugin, slot_type, database, confirmed_flush_lsn::text FROM pg_catalog.pg_replication_slots WHERE slot_name = {}",
                quote_literal(&self.slot)
            ),
        )?;
        match rows.first() {
            Some(r) if rows.len() == 1 && r.len() >= 3 => {
                let (plugin, kind, db) = (text(r, 0), text(r, 1), text(r, 2));
                // Where the slot's stream starts now: none while it has no consistent point.
                st.start = Lsn::parse(&text(r, 3)).unwrap_or_default();
                if plugin != "pgoutput" || kind != "logical" || db != self.database() {
                    return Err(format!(
                        "postgres: the slot {} is {kind} of plugin {plugin} on database {db}, not logical of pgoutput on {}",
                        self.slot,
                        self.database()
                    ));
                }
            }
            _ if !self.create => {
                return Err(format!(
                    "postgres: the slot {} does not exist: create it, or set create",
                    self.slot
                ));
            }
            _ if may_create => {
                // The snapshot exported is this connection's until its next command: the run
                // reads the tables in it before START_REPLICATION.
                let o = SlotOptions {
                    plugin: "pgoutput".into(),
                    snapshot: if export {
                        Snapshot::Export
                    } else {
                        Snapshot::Nothing
                    },
                    ..SlotOptions::default()
                };
                let slot = c
                    .create_replication_slot(&self.slot, &o)
                    .map_err(|e| e.to_string())?;
                st.start = slot.consistent_point;
                st.slot = Some(slot);
            }
            _ => {}
        }
        Ok(st)
    }

    fn database(&self) -> &str {
        &self.db
    }
}

const IDENTITIES: &str = "SELECT n.nspname, c.relname, c.relreplident,
  (SELECT json_agg(a.attname ORDER BY k.i) FROM pg_catalog.pg_index x
     CROSS JOIN LATERAL unnest(x.indkey::int2[]) WITH ORDINALITY AS k(attnum, i)
     JOIN pg_catalog.pg_attribute a ON a.attrelid = x.indrelid AND a.attnum = k.attnum
   WHERE x.indrelid = c.oid AND x.indisprimary),
  (SELECT json_agg(a.attname ORDER BY k.i) FROM pg_catalog.pg_index x
     CROSS JOIN LATERAL unnest(x.indkey::int2[]) WITH ORDINALITY AS k(attnum, i)
     JOIN pg_catalog.pg_attribute a ON a.attrelid = x.indrelid AND a.attnum = k.attnum
   WHERE x.indrelid = c.oid AND x.indisreplident),
  (SELECT json_agg(a.attname ORDER BY a.attnum) FROM pg_catalog.pg_attribute a
   WHERE a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped AND a.attgenerated = '')
FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
WHERE (n.nspname, c.relname) IN (";

impl PgSource {
    /// Finds the publication's tables, their keys and how the snapshot reads them; with
    /// `create`, and `may_create`, makes a missing publication. A job reads tables alone: it
    /// takes `tables` when there is no publication, and checks no replica identity.
    fn publication<C: SqlConn + ?Sized>(
        &self,
        c: &mut C,
        may_create: bool,
        job: bool,
    ) -> Result<Setup, String> {
        let pubq = quote_literal(&self.publication);
        let rows = query(
            c,
            &format!(
                "SELECT pubupdate, pubdelete FROM pg_catalog.pg_publication WHERE pubname = {pubq}"
            ),
        )?;
        let mut tables: Vec<String> = Vec::new();
        let mut st = Setup::default();
        let keyed = match rows.first() {
            Some(r) if rows.len() == 1 && r.len() == 2 => {
                let keyed = !job && (text(r, 0) == "t" || text(r, 1) == "t");
                // Column lists and row filters came with PostgreSQL 15.
                let more = if c.server_version() >= 150_000 {
                    ", attnames, rowfilter"
                } else {
                    ""
                };
                let pt = query(
                    c,
                    &format!(
                        "SELECT schemaname, tablename{more} FROM pg_catalog.pg_publication_tables WHERE pubname = {pubq}"
                    ),
                )?;
                for r in pt.iter().filter(|r| r.len() >= 2) {
                    let ns = format!("{}.{}", text(r, 0), text(r, 1));
                    if r.len() == 4 {
                        st.pubs.insert(ns.clone(), PubTable::of(r));
                    }
                    tables.push(ns);
                }
                for (schema, name) in &self.tables {
                    let ns = format!("{schema}.{name}");
                    if !tables.contains(&ns) {
                        return Err(format!(
                            "postgres: the publication {} has no table {ns}: add it with ALTER PUBLICATION, or leave it out of tables",
                            self.publication
                        ));
                    }
                }
                keyed
            }
            _ if job && !self.tables.is_empty() => {
                for (schema, name) in &self.tables {
                    tables.push(format!("{schema}.{name}"));
                }
                false
            }
            _ if !self.create => {
                return Err(format!(
                    "postgres: the publication {} does not exist: create it, or set create",
                    self.publication
                ));
            }
            _ => {
                let mut list = Vec::new();
                for (schema, name) in &self.tables {
                    list.push(format!(
                        "{}.{}",
                        quote_identifier(schema),
                        quote_identifier(name)
                    ));
                    tables.push(format!("{schema}.{name}"));
                }
                if may_create {
                    c.simple_query(&format!(
                        "CREATE PUBLICATION {} FOR TABLE {}",
                        quote_identifier(&self.publication),
                        list.join(", ")
                    ))
                    .map_err(|e| e.to_string())?;
                }
                !job
            }
        };
        self.identities(c, &tables, keyed, &mut st)?;
        Ok(st)
    }

    /// Reads the tables' primary keys, replica identities and columns, and refuses a table whose
    /// updates and deletes would carry no key.
    fn identities<C: SqlConn + ?Sized>(
        &self,
        c: &mut C,
        tables: &[String],
        keyed: bool,
        st: &mut Setup,
    ) -> Result<(), String> {
        if tables.is_empty() {
            return Ok(());
        }
        let list: Vec<String> = tables
            .iter()
            .map(|t| {
                let (schema, name) = split_table(t);
                format!("({}, {})", quote_literal(schema), quote_literal(name))
            })
            .collect();
        let rows = query(c, &format!("{IDENTITIES}{})", list.join(", ")))?;
        for r in rows.iter().filter(|r| r.len() == 6) {
            let ns = format!("{}.{}", text(r, 0), text(r, 1));
            let pk = names(r, 3, "primary key", &ns)?;
            let ri = names(r, 4, "replica identity", &ns)?;
            let cols = names(r, 5, "columns", &ns)?;
            let ident = text(r, 2);
            let t = TableInfo::new(&ns, &ident, &pk, &ri, &cols, st.pubs.get(&ns));
            st.tables.insert(ns.clone(), Arc::new(t));
            if keyed {
                if ident == "n" {
                    return Err(format!(
                        "postgres: {ns} has REPLICA IDENTITY NOTHING, so its updates and deletes carry no key: give it a primary key or REPLICA IDENTITY FULL"
                    ));
                }
                if ident == "d" && pk.is_empty() {
                    return Err(format!(
                        "postgres: {ns} has no primary key, so its updates and deletes carry no key: add one, or set REPLICA IDENTITY FULL or USING INDEX"
                    ));
                }
            }
            if !pk.is_empty() {
                st.pk.insert(ns, pk);
            }
        }
        if let Some(t) = tables.iter().find(|t| !st.tables.contains_key(*t)) {
            return Err(format!("postgres: the table {t} does not exist"));
        }
        Ok(())
    }

    /// Takes a saved checkpoint: the slot is told it at once.
    fn take_confirm(&self, p: &str) {
        let Ok(l) = parse_position(Some(p)) else {
            return;
        };
        if l.0 == 0 {
            return;
        }
        {
            let mut st = lock(&self.sh.st);
            st.confirmed = st.confirmed.max(l);
        }
        self.sh.wake();
    }

    fn server_end(&self, l: Lsn) {
        let mut st = lock(&self.sh.st);
        st.end = st.end.max(l);
    }

    /// One run: the connection made and checked, the snapshot read when there is no checkpoint
    /// (`snapshot` `initial`) or the rest of the one the checkpoint is in, then the stream
    /// started from `from`, the snapshot's point, or the slot's confirmed position, and
    /// followed.
    fn run_on(
        &self,
        ctx: &Ctx,
        conn_ctx: &Ctx,
        run: &Run<'_>,
        from: Lsn,
        prev: Option<SnapshotState>,
    ) -> Result<(), String> {
        let mut c = (self.dial)(conn_ctx)?;
        let fresh = run.from.is_none() && !self.snapshot_never && !run.once;
        let setup = self.prepare(&mut *c, true, fresh)?;
        // A snapshot with tables to read saves its start (itself, none of it read) before its
        // first record.
        let (from, saved) = if fresh || prev.is_some() {
            self.snapshot(conn_ctx, run, &setup, from, prev)?
        } else {
            self.drop_held();
            (from, false)
        };
        let target = if run.once {
            c.identify_system().map_err(|e| e.to_string())?.xlog_pos
        } else {
            Lsn(0)
        };
        let publ = quote_identifier(&self.publication);
        let mut opts = vec![("proto_version", "1"), ("publication_names", publ.as_str())];
        // Protocol 2 and streaming from PostgreSQL 14; 1 before.
        if c.server_version() >= 140_000 && !self.streaming_off {
            opts = vec![
                ("proto_version", "2"),
                ("publication_names", publ.as_str()),
                ("streaming", "on"),
            ];
        }
        c.start_replication(&self.slot, from, &opts)
            .map_err(|e| e.to_string())?;
        // A pipeline without a checkpoint keeps the stream's start before any record (fit's
        // SaveStart): a run killed before its first checkpoint starts again from there, not
        // from wherever the slot is by then. A snapshot saved its own; one with nothing to
        // read (no table) saved none, and its start is the stream's (a gap fit leaves
        // open).
        let start = if from.0 > 0 { from } else { setup.start };
        if !saved && start.0 > 0 && !run.once {
            run.save_start(&lsn_position(start))?;
        }
        {
            let mut st = lock(&self.sh.st);
            st.confirmed = from;
            st.emitted = from;
            st.idle = from;
        }

        let pipe = Arc::new(Pipe::default());
        let conn_wake = c.waker();
        {
            let p = Arc::clone(&pipe);
            *lock(&self.sh.wake) = Some(Arc::new(move || {
                p.wake();
                conn_wake();
            }));
        }
        let hook = {
            let p = Arc::clone(&pipe);
            ctx.on_cancel(move || p.notify())
        };
        let pump = Pump {
            sh: Arc::clone(&self.sh),
            pipe: Arc::clone(&pipe),
            interval: self.status_interval,
            once: run.once,
            silent: self.status_interval.saturating_add(self.timeout),
            slot: self.slot.clone(),
            lag_warning: self.lag_warning,
        };
        let h = std::thread::Builder::new()
            .name("akit-sync-pgwal".into())
            .spawn(move || pump.run(c));
        let res = match h {
            Ok(h) => {
                let mut d = pgoutput::Decoder::new(setup.pk, from, self.spool_dir.clone());
                let res = self.follow(ctx, run, &pipe, &mut d, from, target);
                drop(d);
                pipe.stop();
                self.sh.wake();
                if !pipe.wait_done(PUMP_GRACE) {
                    conn_ctx.cancel();
                }
                let _ = h.join();
                res
            }
            Err(e) => Err(format!("postgres: starting the stream's thread: {e}")),
        };
        *lock(&self.sh.wake) = None;
        if let Some(k) = hook {
            ctx.forget(k);
        }
        res
    }

    /// Takes the pump's messages and hands on their records, until `ctx` is done, the stream
    /// fails, or a job reaches `target`.
    fn follow(
        &self,
        ctx: &Ctx,
        run: &Run<'_>,
        pipe: &Pipe,
        d: &mut pgoutput::Decoder,
        from: Lsn,
        target: Lsn,
    ) -> Result<(), String> {
        let mut reached = Lsn(0);
        let mut emit = |r: Record| run.emit(r);
        // The ends of transactions of other tables, and the keepalives' positions between
        // transactions, move the checkpoint as position-only records, so that a quiet table's
        // follows the WAL (fit's EmitPosition); the pipeline takes one a checkpoint_interval.
        let quiet = |l: Lsn| {
            run.emit_position(|| lsn_position(l))
                .map_err(|e| e.to_string())
        };
        loop {
            if run.once && target.0 > 0 && reached >= target && !d.in_tx && !d.spooling() {
                return Ok(());
            }
            let item = pipe.pop(ctx)?;
            let res = self.take(item, d, from, &mut reached, &mut emit, &quiet);
            // The lag as the message leaves it, told the pipeline (fit's ReportLag).
            let lag = lock(&self.sh.st).lag();
            run.report_lag(i64::try_from(lag).unwrap_or(i64::MAX), LAG_BYTES);
            res?;
        }
    }

    /// Takes one of the pump's messages: `reached`, how far the stream has come.
    fn take(
        &self,
        item: Item,
        d: &mut pgoutput::Decoder,
        from: Lsn,
        reached: &mut Lsn,
        emit: &mut dyn FnMut(Record) -> Result<(), Stopped>,
        quiet: &dyn Fn(Lsn) -> Result<(), String>,
    ) -> Result<(), String> {
        match item {
            Item::Data { end, data } => {
                self.server_end(end);
                let Some(c) = d.handle(&data, emit).map_err(|e| e.to_string())? else {
                    return Ok(());
                };
                *reached = (*reached).max(c.end);
                {
                    let mut st = lock(&self.sh.st);
                    if c.emitted {
                        st.emitted = st.emitted.max(c.end);
                    }
                    st.idle = st.idle.max(c.end);
                }
                if !c.emitted && c.end > from {
                    quiet(c.end)?;
                }
            }
            Item::Keepalive { end, reply } => {
                self.server_end(end);
                // Mid-transaction, the server has read past the commit of the transaction it is
                // sending; between them, everything before its position has come.
                if !d.in_tx {
                    *reached = (*reached).max(end);
                    {
                        let mut st = lock(&self.sh.st);
                        st.idle = st.idle.max(end);
                    }
                    if !d.spooling() && end > from {
                        quiet(end)?;
                    }
                }
                if reply {
                    self.sh.wake();
                }
            }
        }
        Ok(())
    }
}

impl Source for PgSource {
    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        let (from, prev) = parse_source_position(run.from.as_deref())?;
        let conn_ctx = ctx.child();
        let res = self.run_on(ctx, &conn_ctx, run, from, prev);
        conn_ctx.cancel();
        match res {
            Err(_) if ctx.is_done() => Err(Stopped.to_string()),
            res => res,
        }
    }

    fn chunker(&self) -> Option<&dyn Chunker> {
        Some(self)
    }

    fn confirm(&self, position: &str) {
        self.take_confirm(position);
    }
}

/// A message of the stream, as the pump hands it on.
#[derive(Debug)]
enum Item {
    Data { end: Lsn, data: Vec<u8> },
    Keepalive { end: Lsn, reply: bool },
}

impl Item {
    fn size(&self) -> usize {
        match self {
            Item::Data { data, .. } => data.len(),
            Item::Keepalive { .. } => 0,
        }
    }
}

#[derive(Debug, Default)]
struct PipeState {
    items: VecDeque<Item>,
    bytes: usize,
    /// The run ends: the pump stops.
    stop: bool,
    /// A status is due: the pump sends it.
    woken: bool,
    /// The pump has stopped, with the stream's error.
    ended: Option<String>,
    done: bool,
}

/// The queue between the pump and the source's thread, bounded by [`PIPE_ITEMS`] and
/// [`PIPE_BYTES`].
#[derive(Debug, Default)]
struct Pipe {
    m: Mutex<PipeState>,
    cv: Condvar,
}

impl Pipe {
    fn state(&self) -> MutexGuard<'_, PipeState> {
        lock(&self.m)
    }

    fn notify(&self) {
        let _g = self.state();
        self.cv.notify_all();
    }

    fn wake(&self) {
        self.state().woken = true;
        self.cv.notify_all();
    }

    fn take_woken(&self) -> bool {
        std::mem::take(&mut self.state().woken)
    }

    fn stop(&self) {
        self.state().stop = true;
        self.cv.notify_all();
    }

    fn stopping(&self) -> bool {
        self.state().stop
    }

    /// The pump's end, with the stream's error.
    fn end(&self, why: String) {
        let mut s = self.state();
        s.ended.get_or_insert(why);
        s.done = true;
        drop(s);
        self.cv.notify_all();
    }

    fn wait_done(&self, d: Duration) -> bool {
        let until = Instant::now().checked_add(d);
        let mut s = self.state();
        while !s.done {
            let left = until.map_or(d, |u| u.saturating_duration_since(Instant::now()));
            if left.is_zero() {
                return false;
            }
            s = self
                .cv
                .wait_timeout(s, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        true
    }

    /// Queues `it` once there is room, until `until`, a wake or the run's end: `it` back when
    /// it is not queued.
    fn push(&self, it: Item, until: Instant) -> Result<(), Item> {
        let size = it.size();
        let mut s = self.state();
        loop {
            if s.stop {
                return Ok(());
            }
            if s.items.is_empty()
                || (s.items.len() < PIPE_ITEMS && s.bytes.saturating_add(size) <= PIPE_BYTES)
            {
                s.bytes = s.bytes.saturating_add(size);
                s.items.push_back(it);
                drop(s);
                self.cv.notify_all();
                return Ok(());
            }
            let left = until.saturating_duration_since(Instant::now());
            if s.woken || left.is_zero() {
                return Err(it);
            }
            s = self
                .cv
                .wait_timeout(s, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// The next message, waiting for one; the stream's error once the pump has stopped and
    /// everything it read is taken, or [`Stopped`]'s once `ctx` is done.
    fn pop(&self, ctx: &Ctx) -> Result<Item, String> {
        let mut s = self.state();
        loop {
            if ctx.is_done() {
                return Err(Stopped.to_string());
            }
            if let Some(it) = s.items.pop_front() {
                s.bytes = s.bytes.saturating_sub(it.size());
                drop(s);
                self.cv.notify_all();
                return Ok(it);
            }
            if let Some(e) = &s.ended {
                return Err(e.clone());
            }
            s = self.cv.wait(s).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// The thread that owns a run's connection: it reads the stream into the pipe and sends the
/// standby status.
struct Pump {
    sh: Arc<Shared>,
    pipe: Arc<Pipe>,
    interval: Duration,
    once: bool,
    /// How long the server may stay silent, asked for a reply, before the connection is taken
    /// for dead.
    silent: Duration,
    slot: String,
    lag_warning: u64,
}

impl Pump {
    fn run(self, mut c: Box<dyn ReplConn>) {
        let why = self.pump(&mut *c);
        drop(c);
        self.pipe.end(why);
    }

    /// Pumps until the run ends, or the stream fails: why it stopped.
    fn pump(&self, c: &mut dyn ReplConn) -> String {
        let later = |d: Duration| {
            let now = Instant::now();
            now.checked_add(d)
                .or_else(|| now.checked_add(Duration::from_secs(3600)))
                .unwrap_or(now)
        };
        let mut next = Instant::now();
        // Messages received, and as of the last status: a status after none asks for a reply.
        let (mut received, mut at_status) = (0u64, 0u64);
        // Since when the pump has waited for the server with nothing to hand on.
        let mut waiting = Instant::now();
        let mut held: Option<Item> = None;
        loop {
            if self.pipe.stopping() {
                return "postgres: the run ended".into();
            }
            let woken = self.pipe.take_woken();
            if woken || Instant::now() >= next {
                let reply = self.once || received == at_status;
                at_status = received;
                if let Err(e) = self.send_status(c, reply) {
                    return e;
                }
                next = later(self.interval);
            }
            if let Some(it) = held.take() {
                match self.pipe.push(it, next) {
                    Ok(()) => waiting = Instant::now(),
                    Err(it) => {
                        held = Some(it);
                        continue;
                    }
                }
            }
            if waiting.elapsed() > self.silent {
                return format!(
                    "postgres: nothing from the server in {:?}, though asked for a reply",
                    self.silent
                );
            }
            match c.wait_replication(next) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(e) => return e.to_string(),
            }
            let it = match c.receive_replication() {
                Ok(ReplicationMessage::XLogData(x)) => Item::Data {
                    end: x.server_end,
                    data: x.data.to_vec(),
                },
                Ok(ReplicationMessage::Keepalive(k)) => {
                    // The server wants a status now: it is sent before anything else.
                    if k.reply_requested {
                        next = Instant::now();
                    }
                    Item::Keepalive {
                        end: k.server_end,
                        reply: k.reply_requested,
                    }
                }
                Err(e) => return e.to_string(),
            };
            received = received.wrapping_add(1);
            held = Some(it);
        }
    }

    /// Tells the server the position the slot may let go, and warns once its lag passes
    /// `lag_warning` (an info line once it falls back).
    fn send_status(&self, c: &mut dyn ReplConn, reply: bool) -> Result<(), String> {
        let (f, lag, changed, warn) = {
            let mut st = lock(&self.sh.st);
            let f = st.flush();
            let lag = st.lag();
            let warn = lag > self.lag_warning;
            let changed = warn != st.warned;
            st.warned = warn;
            (f, lag, changed, warn)
        };
        if changed {
            if warn {
                akit_observe::logger::log(
                    Logger::Sync,
                    Level::Warn,
                    format_args!(
                        "sync postgres: the slot {} is {lag} bytes of WAL behind the server, which keeps them until the sinks catch up",
                        self.slot
                    ),
                );
            } else {
                akit_observe::logger::log(
                    Logger::Sync,
                    Level::Info,
                    format_args!(
                        "sync postgres: the slot {} has caught up to {lag} bytes behind the server",
                        self.slot
                    ),
                );
            }
        }
        c.send_standby_status(StandbyStatus {
            write: f,
            flush: f,
            apply: f,
            reply_requested: reply,
        })
        .map_err(|e| e.to_string())
    }
}
