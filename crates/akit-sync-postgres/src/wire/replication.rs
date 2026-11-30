//! The replication connection's commands (fit's `replication.go`): `IDENTIFY_SYSTEM`, logical
//! slots created and dropped, and `START_REPLICATION`'s stream of `XLogData` and keepalives,
//! answered with standby status updates.

use std::fmt;

use akit_sync::Time;

use super::types::{pg_now, pg_time};
use super::{Conn, Error, QueryResult, Rd, parse_error, quote_identifier, quote_literal};

/// A position in the write-ahead log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Lsn(pub u64);

impl fmt::Display for Lsn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:X}/{:X}", self.0 >> 32, self.0 & 0xFFFF_FFFF)
    }
}

impl Lsn {
    /// An LSN written as PostgreSQL writes it, `16/B374D848`.
    ///
    /// # Errors
    ///
    /// Anything else.
    pub fn parse(s: &str) -> Result<Lsn, Error> {
        let bad = || Error::Other(format!("a bad LSN {s:?}"));
        let (hi, lo) = s.split_once('/').ok_or_else(bad)?;
        let h = u32::from_str_radix(hi, 16).map_err(|_| bad())?;
        let l = u32::from_str_radix(lo, 16).map_err(|_| bad())?;
        Ok(Lsn((u64::from(h) << 32) | u64::from(l)))
    }
}

/// `IDENTIFY_SYSTEM`'s answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct System {
    /// The cluster's system identifier.
    pub system_id: String,
    /// The current timeline.
    pub timeline: i64,
    /// The current WAL flush position.
    pub xlog_pos: Lsn,
    /// The database connected to.
    pub db_name: String,
}

/// The snapshot action of `CREATE_REPLICATION_SLOT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Snapshot {
    /// Export a snapshot, usable until the next command on the connection.
    Export,
    /// Use the snapshot for the connection's open transaction.
    Use,
    /// No snapshot (the default).
    #[default]
    Nothing,
}

impl Snapshot {
    /// The action's name: `export`, `use`, `nothing`.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Snapshot::Export => "export",
            Snapshot::Use => "use",
            Snapshot::Nothing => "nothing",
        }
    }

    /// The action named `s`; empty is `nothing`.
    ///
    /// # Errors
    ///
    /// Another name.
    pub fn parse(s: &str) -> Result<Snapshot, Error> {
        match s {
            "export" => Ok(Snapshot::Export),
            "use" => Ok(Snapshot::Use),
            "" | "nothing" => Ok(Snapshot::Nothing),
            _ => Err(Error::Other(format!("unknown snapshot action {s:?}"))),
        }
    }
}

/// `CREATE_REPLICATION_SLOT`'s options.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SlotOptions {
    /// A temporary slot, dropped with the connection.
    pub temporary: bool,
    /// The output plugin: `pgoutput` when empty.
    pub plugin: String,
    /// The snapshot action.
    pub snapshot: Snapshot,
}

/// `CREATE_REPLICATION_SLOT`'s answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Slot {
    /// The slot's name.
    pub name: String,
    /// Where the slot's stream starts.
    pub consistent_point: Lsn,
    /// The exported snapshot, for `SET TRANSACTION SNAPSHOT` on another connection while this
    /// one stays idle.
    pub snapshot_name: String,
    /// The output plugin.
    pub plugin: String,
}

/// A piece of the stream: for pgoutput, one message of the plugin's protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XLogData<'a> {
    /// Where the data starts in the WAL.
    pub wal_start: Lsn,
    /// The end of the WAL on the server.
    pub server_end: Lsn,
    /// The server's clock when it sent it.
    pub server_time: Time,
    /// The data, until the next receive.
    pub data: &'a [u8],
}

/// The server's primary keepalive message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keepalive {
    /// The end of the WAL on the server.
    pub server_end: Lsn,
    /// The server's clock when it sent it.
    pub server_time: Time,
    /// The server asks for a standby status update at once.
    pub reply_requested: bool,
}

/// A message of the replication stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplicationMessage<'a> {
    /// WAL data.
    XLogData(XLogData<'a>),
    /// A keepalive.
    Keepalive(Keepalive),
}

/// A standby status update: the positions written, flushed and applied. A logical slot's
/// `confirmed_flush_lsn` follows `flush`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StandbyStatus {
    /// Written.
    pub write: Lsn,
    /// Flushed.
    pub flush: Lsn,
    /// Applied.
    pub apply: Lsn,
    /// Asks the server for a keepalive at once.
    pub reply_requested: bool,
}

impl Conn {
    fn replication_command(&mut self, cmd: &str) -> Result<QueryResult, Error> {
        if !self.cfg.replication {
            return Err(Error::Other(
                "a replication command on a connection without replication".into(),
            ));
        }
        Ok(self
            .simple_query(cmd)?
            .into_iter()
            .next()
            .unwrap_or_default())
    }

    /// Runs `IDENTIFY_SYSTEM`.
    ///
    /// # Errors
    ///
    /// Not a replication connection, an answer without a position, the server's error, or the
    /// connection's.
    pub fn identify_system(&mut self) -> Result<System, Error> {
        let r = self.replication_command("IDENTIFY_SYSTEM")?;
        Ok(System {
            system_id: r.col("systemid"),
            timeline: r.col("timeline").parse().unwrap_or(0),
            xlog_pos: Lsn::parse(&r.col("xlogpos"))?,
            db_name: r.col("dbname"),
        })
    }

    /// Creates a logical slot, with the new syntax on PostgreSQL 15 and later and the old one
    /// before.
    ///
    /// # Errors
    ///
    /// Not a replication connection, an answer without a position, the server's error, or the
    /// connection's.
    pub fn create_replication_slot(&mut self, name: &str, o: &SlotOptions) -> Result<Slot, Error> {
        let plugin = if o.plugin.is_empty() {
            "pgoutput"
        } else {
            &o.plugin
        };
        let mut b = format!("CREATE_REPLICATION_SLOT {}", quote_identifier(name));
        if o.temporary {
            b.push_str(" TEMPORARY");
        }
        b.push_str(" LOGICAL ");
        b.push_str(&quote_identifier(plugin));
        if self.server_version() >= 150_000 {
            b.push_str(&format!(" (SNAPSHOT {})", quote_literal(o.snapshot.name())));
        } else {
            b.push_str(match o.snapshot {
                Snapshot::Export => " EXPORT_SNAPSHOT",
                Snapshot::Use => " USE_SNAPSHOT",
                Snapshot::Nothing => " NOEXPORT_SNAPSHOT",
            });
        }
        let r = self.replication_command(&b)?;
        Ok(Slot {
            name: r.col("slot_name"),
            consistent_point: Lsn::parse(&r.col("consistent_point"))?,
            snapshot_name: r.col("snapshot_name"),
            plugin: r.col("output_plugin"),
        })
    }

    /// Drops a slot; with `wait`, it waits for a slot in use by another connection to be
    /// released instead of failing.
    ///
    /// # Errors
    ///
    /// Not a replication connection, the server's error, or the connection's.
    pub fn drop_replication_slot(&mut self, name: &str, wait: bool) -> Result<(), Error> {
        let mut cmd = format!("DROP_REPLICATION_SLOT {}", quote_identifier(name));
        if wait {
            cmd.push_str(" WAIT");
        }
        self.replication_command(&cmd).map(|_| ())
    }

    /// Runs `START_REPLICATION SLOT name LOGICAL start (options)`, with the plugin's options
    /// as name-value pairs (`("proto_version", "2")`, `("publication_names", "p1")`), quoted
    /// here. On success the connection is in the replication stream:
    /// [`receive_replication`](Conn::receive_replication) reads it,
    /// [`send_standby_status`](Conn::send_standby_status) answers it,
    /// [`end_replication`](Conn::end_replication) leaves it.
    ///
    /// # Errors
    ///
    /// Not a replication connection, the server's error, or the connection's.
    pub fn start_replication(
        &mut self,
        slot: &str,
        start: Lsn,
        options: &[(&str, &str)],
    ) -> Result<(), Error> {
        if !self.cfg.replication {
            return Err(Error::Other(
                "START_REPLICATION on a connection without replication".into(),
            ));
        }
        let mut b = format!(
            "START_REPLICATION SLOT {} LOGICAL {start}",
            quote_identifier(slot)
        );
        if !options.is_empty() {
            let opts: Vec<String> = options
                .iter()
                .map(|(k, v)| format!("{} {}", quote_identifier(k), quote_literal(v)))
                .collect();
            b.push_str(&format!(" ({})", opts.join(", ")));
        }
        self.enter()?;
        self.send_query(&b)?;
        match self.recv()? {
            b'W' => {
                self.busy = true;
                self.streaming = true;
                Ok(())
            }
            b'E' => {
                let e = parse_error(&self.msg).into();
                Err(self.drain_err(e))
            }
            t => Err(self.unexpected(t, "START_REPLICATION")),
        }
    }

    /// Reads the stream's next message, valid until the next call. Its wait is bounded by
    /// [`Config::timeout`](super::Config::timeout), past which the connection breaks: the
    /// server's keepalives come well within it.
    ///
    /// # Errors
    ///
    /// Not in a stream, [`Error::ReplicationEnded`] when the server ends it, the server's error
    /// (which ends the stream and leaves the connection usable), or the connection's.
    pub fn receive_replication(&mut self) -> Result<ReplicationMessage<'_>, Error> {
        if !self.streaming {
            return Err(Error::Other("not in a replication stream".into()));
        }
        self.busy = false;
        let entered = self.enter();
        self.busy = true;
        entered?;
        // The message's kind is found first, its body read after: what is returned borrows it.
        let kind = loop {
            match self.recv()? {
                b'd' => match self.msg.first() {
                    None => return Err(self.proto_err("CopyData")),
                    Some(&k @ (b'w' | b'k')) => break k,
                    // Other CopyData kinds are skipped.
                    Some(_) => {}
                },
                b'c' => return Err(Error::ReplicationEnded),
                b'E' => {
                    self.streaming = false;
                    self.busy = false;
                    let e = parse_error(&self.msg).into();
                    return Err(self.drain_err(e));
                }
                t => return Err(self.unexpected(t, "replication")),
            }
        };
        let mut r = Rd(self.msg.get(1..).unwrap_or_default());
        if kind == b'w' {
            let (Some(start), Some(end), Some(at)) = (r.u64(), r.u64(), r.i64()) else {
                return Err(self.proto_err("XLogData"));
            };
            return Ok(ReplicationMessage::XLogData(XLogData {
                wal_start: Lsn(start),
                server_end: Lsn(end),
                server_time: pg_time(at),
                data: self.msg.get(25..).unwrap_or_default(),
            }));
        }
        let (Some(end), Some(at), Some(reply)) = (r.u64(), r.i64(), r.u8()) else {
            return Err(self.proto_err("PrimaryKeepalive"));
        };
        Ok(ReplicationMessage::Keepalive(Keepalive {
            server_end: Lsn(end),
            server_time: pg_time(at),
            reply_requested: reply != 0,
        }))
    }

    /// Waits for the stream's next message without reading it: until `until`, a wake of
    /// [`waker`](Conn::waker)'s, or the connection's context. True when a
    /// [`receive_replication`](Conn::receive_replication) would not wait for the server to begin
    /// one (part of it is here, or the connection closed or stopping, which the receive
    /// reports); false at `until` or a wake, the connection as it was. It is how the connection's
    /// thread sends standby status on a timer of its own while the server is quiet.
    ///
    /// # Errors
    ///
    /// Not in a stream, or the connection broken.
    pub fn wait_replication(&mut self, until: std::time::Instant) -> Result<bool, Error> {
        if !self.streaming {
            return Err(Error::Other("not in a replication stream".into()));
        }
        if let Some(e) = self.err() {
            return Err(e);
        }
        if self.rpos < self.rlen || self.more {
            return Ok(true);
        }
        Ok(self.tr.io().stream().wait(&self.ctx, until))
    }

    /// What wakes [`wait_replication`](Conn::wait_replication) from another thread: one that
    /// has a standby status to send now (a checkpoint saved).
    #[must_use]
    pub fn waker(&self) -> akit_sync_net::Waker {
        self.tr.io().stream().waker()
    }

    /// Sends a standby status update. It runs on the connection's thread, between receives
    /// ([`wait_replication`](Conn::wait_replication) waits for the next one within a time).
    ///
    /// # Errors
    ///
    /// Not in a stream, or the connection's.
    pub fn send_standby_status(&mut self, s: StandbyStatus) -> Result<(), Error> {
        if !self.streaming {
            return Err(Error::Other("not in a replication stream".into()));
        }
        if let Some(e) = self.err() {
            return Err(e);
        }
        let i = self.begin(b'd');
        self.wbuf.push(b'r');
        for v in [s.write.0, s.flush.0, s.apply.0] {
            self.wbuf.extend_from_slice(&v.to_be_bytes());
        }
        self.wbuf.extend_from_slice(&pg_now().to_be_bytes());
        self.wbuf.push(u8::from(s.reply_requested));
        self.end(i)?;
        self.flush().map_err(|e| {
            Error::Other(format!(
                "standby status: {}",
                e.to_string().trim_start_matches("postgres: ")
            ))
        })
    }

    /// Leaves the stream: sends CopyDone and reads what the server sends until it is ready for
    /// commands again. Nothing when not in a stream.
    ///
    /// # Errors
    ///
    /// The server's error, or the connection's.
    pub fn end_replication(&mut self) -> Result<(), Error> {
        if !self.streaming {
            return Ok(());
        }
        self.busy = false;
        self.enter()?;
        self.streaming = false;
        let i = self.begin(b'c');
        self.end(i)?;
        self.flush()?;
        let mut qerr: Option<Error> = None;
        loop {
            match self.recv()? {
                b'E' => {
                    if qerr.is_none() {
                        qerr = Some(parse_error(&self.msg).into());
                    }
                }
                b'Z' => {
                    self.ready();
                    return qerr.map_or(Ok(()), Err);
                }
                _ => {}
            }
        }
    }
}
