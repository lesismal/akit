//! The events but the table maps and the rows (fit's `events.go`): rotate, XID, query, GTIDs,
//! heartbeats, MariaDB's GTID list and checkpoint, and MySQL's transaction payload, with
//! MariaDB's zlib and MySQL's ZSTD uncompressed within a bound.

use std::fmt;

use super::rd::{self, Rd};
use super::serial::{Message, read_varlen};
use super::{Decoder, Error, Event, EventType, Header, malformed, too_large, unsupported};

/// Names the next binlog file and the position to read it from: at a file's end, and first in a
/// replica's stream (an artificial one, with a `log_pos` of 0).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Rotate {
    /// Where to read the next file from.
    pub position: u64,
    /// The next file's name.
    pub next_file: String,
}

/// Ends a transaction of a transactional engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Xid {
    /// The transaction's XID.
    pub xid: u64,
}

/// A statement: `BEGIN` of a transaction of rows events, a DDL, `COMMIT` of a
/// non-transactional engine's.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Query {
    /// The thread that ran it.
    pub thread_id: u32,
    /// How long it ran, in seconds.
    pub exec_time: u32,
    /// Its error code.
    pub error_code: u16,
    /// The statement's status variables (SQL mode, charset, ...) as the server wrote them.
    pub status_vars: Vec<u8>,
    /// The statement's default database.
    pub schema: String,
    /// The statement.
    pub sql: String,
}

/// The statement of the rows events after it: MySQL's `Rows_query`
/// (`binlog_rows_query_log_events`) or MariaDB's `Annotate_rows`
/// (`binlog_annotate_row_events`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RowsQuery {
    /// The statement.
    pub sql: String,
}

/// What a server sends a replica while it has nothing to send: the file it is at and the
/// position there.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Heartbeat {
    /// The file.
    pub log_file: String,
    /// The position in it.
    pub position: u64,
}

/// Begins a transaction of MySQL: its GTID (`Anonymous_gtid` when GTIDs are off, with SID and
/// GNO zero), and the logical clock and timestamps of 5.7 and 8.0. Timestamps are microseconds
/// since the epoch.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Gtid {
    /// The event's flags.
    pub flags: u8,
    /// The source's UUID.
    pub sid: [u8; 16],
    /// The transaction's number.
    pub gno: i64,
    /// The GTID's tag, MySQL 8.3's tagged GTIDs.
    pub tag: String,
    /// The logical clock.
    pub last_committed: i64,
    /// The logical clock.
    pub sequence_number: i64,
    /// When this server committed it.
    pub immediate_commit_timestamp: u64,
    /// When the source committed it.
    pub original_commit_timestamp: u64,
    /// The transaction's size in the binlog, this event included.
    pub transaction_length: u64,
    /// This server's version.
    pub immediate_server_version: u32,
    /// The source's version.
    pub original_server_version: u32,
    /// The commit group's ticket.
    pub commit_group_ticket: u64,
    /// An `Anonymous_gtid`, of a server with GTIDs off.
    pub anonymous: bool,
}

/// `u` as MySQL writes a server's UUID.
#[must_use]
pub fn format_uuid(u: &[u8; 16]) -> String {
    let mut s = String::with_capacity(36);
    for (i, c) in u.iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) {
            s.push('-');
        }
        s.push_str(&format!("{c:02x}"));
    }
    s
}

impl fmt::Display for Gtid {
    /// The GTID as MySQL writes it: `uuid:gno`, or `uuid:tag:gno`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&format_uuid(&self.sid))?;
        if !self.tag.is_empty() {
            write!(f, ":{}", self.tag)?;
        }
        write!(f, ":{}", self.gno)
    }
}

/// `v`'s lowest byte.
fn low8(v: u64) -> u8 {
    let [b, ..] = v.to_le_bytes();
    b
}

/// `v`'s lowest four bytes.
fn low32(v: u64) -> u32 {
    let [a, b, c, d, ..] = v.to_le_bytes();
    u32::from_le_bytes([a, b, c, d])
}

/// `v`'s bits as a signed integer, as Go's `int64(v)`.
pub(crate) fn signed(v: u64) -> i64 {
    i64::from_le_bytes(v.to_le_bytes())
}

pub(crate) fn decode_gtid(t: EventType, body: &[u8]) -> Result<Gtid, Error> {
    let mut r = Rd::new(body);
    let mut g = Gtid {
        anonymous: t == EventType::ANONYMOUS_GTID,
        flags: r.u8(),
        sid: r.array(),
        gno: signed(r.u64()),
        ..Gtid::default()
    };
    if r.bad {
        return Err(malformed("gtid event"));
    }
    // What follows came with later versions; each part is there when bytes are left for it.
    if !r.b.is_empty() {
        if r.u8() != 2 {
            // LOGICAL_TIMESTAMP_TYPECODE
            return Err(malformed("gtid event: logical clock type"));
        }
        g.last_committed = signed(r.u64());
        g.sequence_number = signed(r.u64());
    }
    if r.b.len() >= 7 {
        g.immediate_commit_timestamp = r.u56();
        g.original_commit_timestamp = g.immediate_commit_timestamp;
        if g.immediate_commit_timestamp & (1 << 55) != 0 {
            g.immediate_commit_timestamp &= !(1 << 55);
            g.original_commit_timestamp = r.u56();
        }
    }
    if !r.b.is_empty() {
        g.transaction_length = r.len_enc().0;
    }
    if r.b.len() >= 4 {
        g.immediate_server_version = r.u32();
        g.original_server_version = g.immediate_server_version;
        if g.immediate_server_version & (1 << 31) != 0 {
            g.immediate_server_version &= !(1 << 31);
            g.original_server_version = r.u32();
        }
    }
    if r.b.len() >= 8 {
        g.commit_group_ticket = r.u64();
    }
    if r.bad {
        return Err(malformed("gtid event"));
    }
    Ok(g)
}

/// MySQL 8.3's `Gtid_tagged_log_event`, a message of MySQL's serialization (see `serial.rs`).
pub(crate) fn decode_tagged_gtid(body: &[u8]) -> Result<Gtid, Error> {
    let ctx = |e: Error| e.context("tagged gtid event");
    let mut m = Message::read(body).map_err(ctx)?;
    let mut g = Gtid::default();
    let mut original = false;
    while m.next() {
        match m.id {
            0 => g.flags = low8(m.uint()),
            1 => m.bytes(&mut g.sid),
            2 => g.gno = m.int(),
            3 => g.tag = rd::text(m.str()),
            4 => g.last_committed = m.int(),
            5 => g.sequence_number = m.int(),
            6 => g.immediate_commit_timestamp = m.uint(),
            7 => {
                g.original_commit_timestamp = m.uint();
                original = true;
            }
            8 => g.transaction_length = m.uint(),
            9 => g.immediate_server_version = low32(m.uint()),
            10 => g.original_server_version = low32(m.uint()),
            11 => g.commit_group_ticket = m.uint(),
            _ => m.skip(),
        }
    }
    if let Some(e) = m.err {
        return Err(ctx(e));
    }
    if !original {
        g.original_commit_timestamp = g.immediate_commit_timestamp;
    }
    if g.original_server_version == 0 {
        g.original_server_version = g.immediate_server_version;
    }
    Ok(g)
}

pub(crate) fn decode_heartbeat_v2(body: &[u8]) -> Result<Heartbeat, Error> {
    let ctx = |e: Error| e.context("heartbeat v2 event");
    let mut m = Message::read(body).map_err(ctx)?;
    let mut h = Heartbeat::default();
    while m.next() {
        match m.id {
            0 => h.log_file = rd::text(m.str()),
            1 => h.position = m.uint(),
            _ => m.skip(),
        }
    }
    if let Some(e) = m.err {
        return Err(ctx(e));
    }
    Ok(h)
}

/// GNOs `start` to `end`, `end` excluded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GtidInterval {
    /// The first GNO.
    pub start: i64,
    /// The GNO after the last.
    pub end: i64,
}

/// The GTIDs of one source (and tag) in a GTID set.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GtidSetEntry {
    /// The source's UUID.
    pub sid: [u8; 16],
    /// The tag, MySQL 8.3's.
    pub tag: String,
    /// The GNOs.
    pub intervals: Vec<GtidInterval>,
}

/// The GTID set of the files before this one, the second event of a file of a server with
/// GTIDs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PreviousGtids {
    /// The set.
    pub set: Vec<GtidSetEntry>,
}

impl fmt::Display for PreviousGtids {
    /// The set as MySQL writes it: `uuid:1-5:7,uuid:tag:1-3`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, e) in self.set.iter().enumerate() {
            if i > 0 {
                f.write_str(",")?;
            }
            f.write_str(&format_uuid(&e.sid))?;
            if !e.tag.is_empty() {
                write!(f, ":{}", e.tag)?;
            }
            for iv in &e.intervals {
                write!(f, ":{}", iv.start)?;
                let last = iv.end.wrapping_sub(1);
                if last != iv.start {
                    write!(f, "-{last}")?;
                }
            }
        }
        Ok(())
    }
}

pub(crate) fn decode_previous_gtids(body: &[u8]) -> Result<PreviousGtids, Error> {
    let bad = || malformed("previous gtids event");
    let mut r = Rd::new(body);
    let head = r.u64();
    // MySQL 8.3 marks a set with tags by its format, 1, in the first and the last byte; the
    // count is then in the six bytes between, and each source's tag follows its UUID, its
    // length a varlen (serial.rs).
    let tagged = head & 0xff == 1 && head >> 56 == 1;
    let n = if tagged {
        (head >> 8) & ((1 << 48) - 1)
    } else {
        head
    };
    // Each entry takes at least 24 bytes.
    if r.bad || n > (r.b.len() / 24) as u64 {
        return Err(bad());
    }
    let mut set = Vec::with_capacity(rd::size(n));
    for _ in 0..n {
        let mut e = GtidSetEntry {
            sid: r.array(),
            ..GtidSetEntry::default()
        };
        if tagged {
            let (tl, k) = read_varlen(r.b);
            r.take(k);
            if k == 0 || tl > 32 {
                return Err(malformed("previous gtids event's tag"));
            }
            e.tag = rd::text(r.take(rd::size(tl)));
        }
        let ni = r.u64();
        if r.bad || ni > (r.b.len() / 16) as u64 {
            return Err(bad());
        }
        e.intervals = (0..ni)
            .map(|_| GtidInterval {
                start: signed(r.u64()),
                end: signed(r.u64()),
            })
            .collect();
        set.push(e);
    }
    if r.bad {
        return Err(bad());
    }
    Ok(PreviousGtids { set })
}

/// MariaDB's GTID flag: a standalone event group.
pub const MARIA_FLAG_STANDALONE: u8 = 1;
/// MariaDB's GTID flag: a commit ID follows.
pub const MARIA_FLAG_GROUP_COMMIT_ID: u8 = 2;
/// MariaDB's GTID flag: transactional.
pub const MARIA_FLAG_TRANSACTIONAL: u8 = 4;
/// MariaDB's GTID flag: may run in parallel.
pub const MARIA_FLAG_ALLOW_PARALLEL: u8 = 8;
/// MariaDB's GTID flag: waited on a lock.
pub const MARIA_FLAG_WAITED: u8 = 16;
/// MariaDB's GTID flag: a DDL.
pub const MARIA_FLAG_DDL: u8 = 32;
/// MariaDB's GTID flag: an XA transaction prepared.
pub const MARIA_FLAG_PREPARED_XA: u8 = 64;
/// MariaDB's GTID flag: an XA transaction completed.
pub const MARIA_FLAG_COMPLETED_XA: u8 = 128;

/// Begins a transaction (or a standalone statement, a DDL) of MariaDB:
/// `domain-server-sequence`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MariaGtid {
    /// The replication domain.
    pub domain: u32,
    /// The server.
    pub server_id: u32,
    /// The sequence number.
    pub sequence: u64,
    /// The flags (`MARIA_FLAG_*`).
    pub flags: u8,
    /// The commit group's ID.
    pub commit_id: u64,
    /// An XA transaction's ID: its format.
    pub xa_format: u32,
    /// An XA transaction's ID: its gtrid.
    pub xa_gtrid: Vec<u8>,
    /// An XA transaction's ID: its bqual.
    pub xa_bqual: Vec<u8>,
    /// The extra flags.
    pub flags_extra: u8,
}

impl MariaGtid {
    /// Whether the event group is one statement without a `COMMIT` or XID after it, a DDL.
    #[must_use]
    pub fn standalone(&self) -> bool {
        self.flags & MARIA_FLAG_STANDALONE != 0
    }
}

impl fmt::Display for MariaGtid {
    /// The GTID as MariaDB writes it: `domain-server-sequence`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{}-{}", self.domain, self.server_id, self.sequence)
    }
}

pub(crate) fn decode_maria_gtid(h: &Header, body: &[u8]) -> Result<MariaGtid, Error> {
    let mut r = Rd::new(body);
    let mut g = MariaGtid {
        server_id: h.server_id,
        sequence: r.u64(),
        domain: r.u32(),
        flags: r.u8(),
        ..MariaGtid::default()
    };
    if g.flags & MARIA_FLAG_GROUP_COMMIT_ID != 0 {
        g.commit_id = r.u64();
    }
    if g.flags & (MARIA_FLAG_PREPARED_XA | MARIA_FLAG_COMPLETED_XA) != 0 {
        g.xa_format = r.u32();
        let gl = usize::from(r.u8());
        let bl = usize::from(r.u8());
        g.xa_gtrid = r.take(gl).to_vec();
        g.xa_bqual = r.take(bl).to_vec();
    }
    if r.bad {
        return Err(malformed("mariadb gtid event"));
    }
    if !r.b.is_empty() {
        g.flags_extra = r.u8();
    }
    Ok(g)
}

/// The GTID state at the start of a MariaDB binlog file: the last GTID of each domain and
/// server.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MariaGtidList {
    /// The list's flags.
    pub flags: u8,
    /// The GTIDs.
    pub gtids: Vec<MariaGtid>,
}

pub(crate) fn decode_maria_gtid_list(body: &[u8]) -> Result<MariaGtidList, Error> {
    let mut r = Rd::new(body);
    let v = r.u32();
    let n = v & ((1 << 28) - 1);
    if r.bad || u64::from(n) > (r.b.len() / 16) as u64 {
        return Err(malformed("gtid list event"));
    }
    let gtids = (0..n)
        .map(|_| MariaGtid {
            domain: r.u32(),
            server_id: r.u32(),
            sequence: r.u64(),
            ..MariaGtid::default()
        })
        .collect();
    Ok(MariaGtidList {
        flags: low8(u64::from(v >> 28)),
        gtids,
    })
}

/// MariaDB's oldest binlog file still needed for crash recovery.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BinlogCheckpoint {
    /// The file.
    pub file: String,
}

/// Transaction compression: ZSTD.
pub const COMPRESSION_ZSTD: u64 = 0;
/// Transaction compression: none.
pub const COMPRESSION_NONE: u64 = 255;

/// MySQL's `Transaction_payload` (`binlog_transaction_compression`): a transaction's events in
/// one, compressed with ZSTD or not; `events` are those events, decoded. The payload
/// uncompressed is at most [`Decoder::max_event_size`].
#[derive(Debug, Clone, Default)]
pub struct Payload {
    /// [`COMPRESSION_ZSTD`] or [`COMPRESSION_NONE`].
    pub compression: u64,
    /// The size the header says the events take uncompressed (0 when it does not say).
    pub uncompressed_size: u64,
    /// The events.
    pub events: Vec<Event>,
}

impl Decoder {
    pub(crate) fn decode_query(&mut self, t: EventType, body: &[u8]) -> Result<Query, Error> {
        let mut r = Rd::new(body);
        let mut q = Query {
            thread_id: r.u32(),
            exec_time: r.u32(),
            ..Query::default()
        };
        let db_len = usize::from(r.u8());
        q.error_code = r.u16();
        let mut vl = 0;
        let ph = super::post_header(self.fd.as_ref(), EventType::QUERY, 13);
        if let Some(extra) = ph.checked_sub(13) {
            vl = usize::from(r.u16());
            r.take(extra);
        }
        q.status_vars = r.take(vl).to_vec();
        q.schema = rd::text(r.take(db_len));
        r.take(1); // NUL
        if r.bad {
            return Err(malformed("query event"));
        }
        let sql = r.rest();
        q.sql = if t == EventType::MARIA_QUERY_COMPRESSED {
            rd::text(&self.uncompress(sql)?)
        } else {
            rd::text(sql)
        };
        Ok(q)
    }

    /// MariaDB's compressed binlog data: a byte `0x80 | n`, the length uncompressed in `n`
    /// big-endian bytes, then zlib's stream.
    pub(crate) fn uncompress(&self, b: &[u8]) -> Result<Vec<u8>, Error> {
        let bad = || malformed("compressed event's header");
        let (&first, rest) = b.split_first().ok_or_else(bad)?;
        let nl = usize::from(first & 7);
        if first & 0xe0 != 0x80 || nl > 4 {
            return Err(bad());
        }
        let (len, data) = rest.split_at_checked(nl).ok_or_else(bad)?;
        let n = rd::size(rd::be_uint(len));
        if n > self.max_event() {
            return Err(too_large(format!(
                "a compressed event of {n} bytes uncompressed, past MaxEventSize {}",
                self.max_event()
            )));
        }
        // What is uncompressed grows with the stream, not with the length it claims.
        let out = akio_deflate::decompress(akio_deflate::Format::Zlib, data, n)
            .map_err(|e| malformed(format!("compressed event: {e:?}")))?;
        if out.len() != n {
            return Err(malformed(format!(
                "compressed event of {} bytes says {n}",
                out.len()
            )));
        }
        Ok(out)
    }

    /// A transaction payload of `n` bytes uncompressed (0 when the header does not say): at
    /// most `max_event_size`, grown as the stream gives it, not as its header claims.
    fn unzstd(&self, b: &[u8], n: u64) -> Result<Vec<u8>, Error> {
        let max = self.max_event();
        if n > max as u64 {
            return Err(too_large(format!(
                "a transaction payload of {n} bytes uncompressed, past MaxEventSize {max}"
            )));
        }
        let out = akio_zstd::decompress(b, max).map_err(|e| match e {
            akio_zstd::Error::TooLarge => too_large(format!(
                "a transaction payload past MaxEventSize {max} uncompressed"
            )),
            e => malformed(format!("transaction payload: {e}")),
        })?;
        if n != 0 && out.len() as u64 != n {
            return Err(malformed(format!(
                "transaction payload of {} bytes uncompressed says {n}",
                out.len()
            )));
        }
        Ok(out)
    }

    pub(crate) fn decode_payload(&mut self, body: &[u8]) -> Result<Payload, Error> {
        let bad = || malformed("transaction payload event");
        let mut r = Rd::new(body);
        let mut p = Payload::default();
        let mut size = body.len() as u64;
        loop {
            let (f, _) = r.len_enc();
            if r.bad {
                return Err(bad());
            }
            if f == 0 {
                // the end of the header
                break;
            }
            let (l, _) = r.len_enc();
            let mut fr = Rd::new(r.take(rd::size(l)));
            let (v, _) = fr.len_enc();
            match f {
                1 => size = v,
                2 => p.compression = v,
                3 => p.uncompressed_size = v,
                _ => {}
            }
            if r.bad || fr.bad {
                return Err(bad());
            }
        }
        let data = r.rest();
        if size != data.len() as u64 {
            return Err(malformed(format!(
                "transaction payload of {} bytes says {size}",
                data.len()
            )));
        }
        let owned;
        let data = match p.compression {
            COMPRESSION_NONE => data,
            COMPRESSION_ZSTD => {
                owned = self.unzstd(data, p.uncompressed_size)?;
                &owned[..]
            }
            c => {
                return Err(unsupported(format!(
                    "a transaction payload compressed with type {c}"
                )));
            }
        };
        // The events inside carry no checksum of their own.
        let sum = self.checksum;
        self.checksum = false;
        let r = self.payload_events(data);
        self.checksum = sum;
        p.events = r?;
        Ok(p)
    }

    fn payload_events(&mut self, mut data: &[u8]) -> Result<Vec<Event>, Error> {
        let mut events = Vec::new();
        while !data.is_empty() {
            let h = Header::parse(data)?;
            let t = h.event_type;
            let split = data.split_at_checked(rd::size(u64::from(h.size)));
            let (ev, rest) = match split {
                Some(s)
                    if t != EventType::TRANSACTION_PAYLOAD
                        && t != EventType::FORMAT_DESCRIPTION =>
                {
                    s
                }
                _ => return Err(malformed("transaction payload's events")),
            };
            events.push(self.decode(ev)?);
            data = rest;
        }
        Ok(events)
    }
}
