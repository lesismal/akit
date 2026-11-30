//! MySQL's and MariaDB's binary log (I180, fit's I173 and its `sync/mysql/binlog`): the events a
//! replica reads and the files a server writes. The format description, rotate, GTIDs (MySQL's,
//! tagged ones included, and MariaDB's), query, table map with its optional metadata, the rows
//! events (v1 and v2, MySQL's partial JSON updates, MariaDB's compressed ones), XID, heartbeats,
//! the previous GTIDs and MariaDB's GTID list, with each event's CRC32 checked. A row's columns
//! come out as the sync role's [`Value`]s, typed by their column (see [`Column`]).
//!
//! A [`Decoder`] keeps what the stream told it so far: the format description (header and
//! post-header lengths, the checksum) and the table maps by ID, which the rows events after them
//! refer to. It keeps nothing of the bytes it is given: an event's strings and values are copies.
//! A [`Reader`] reads the events of a binlog file through one.
//!
//! Decoding is bounded, for the bytes are a peer's: an event is at most
//! [`Decoder::max_event_size`], a table at most [`MAX_COLUMNS`] columns, the table maps kept at
//! most [`Decoder::max_tables`], a JSON document at most 100 levels deep and its text at most 16
//! times its bytes, and the values decoded from one rows event at most
//! [`Decoder::max_rows_size`] (or twice the event's size, if more); past a bound, decoding
//! returns an error rather than allocate. Every buffer grows with the bytes actually read or
//! uncompressed, never with a length a header claims. Nothing here panics on any input; the
//! tests decode every captured event with each byte changed and cut at each length.
//!
//! Not decoded further ([`Body::Unknown`], the body's bytes): `Intvar`, `Rand`, `User_var`,
//! `Stop`, `Incident`, `Ignorable`, `XA_prepare`, view changes, the v0 rows events. Refused:
//! pre-5.0 `DECIMAL`, MariaDB's pre-10.3 temporal format, and an encrypted MariaDB file.
//!
//! [`Value`]: akit_sync::Value

mod events;
mod json;
mod rd;
mod reader;
mod rows;
mod serial;
mod tablemap;
mod values;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use akit_observe::Zone;

pub use events::{
    BinlogCheckpoint, COMPRESSION_NONE, COMPRESSION_ZSTD, Gtid, GtidInterval, GtidSetEntry,
    Heartbeat, MARIA_FLAG_ALLOW_PARALLEL, MARIA_FLAG_COMPLETED_XA, MARIA_FLAG_DDL,
    MARIA_FLAG_GROUP_COMMIT_ID, MARIA_FLAG_PREPARED_XA, MARIA_FLAG_STANDALONE,
    MARIA_FLAG_TRANSACTIONAL, MARIA_FLAG_WAITED, MariaGtid, MariaGtidList, Payload, PreviousGtids,
    Query, Rotate, RowsQuery, Xid, format_uuid,
};
pub use reader::{MAGIC, Reader};
pub use rows::{ROWS_STMT_END, Row, Rows, RowsKind};
pub use tablemap::{
    CHARSET_BINARY, Column, META_COLUMN_CHARSET, META_COLUMN_NAME, META_COLUMN_VISIBILITY,
    META_DEFAULT_CHARSET, META_ENUM_AND_SET_COLUMN_CHARSET, META_ENUM_AND_SET_DEFAULT_CHARSET,
    META_ENUM_STR_VALUE, META_GEOMETRY_TYPE, META_PRIMARY_KEY_WITH_PREFIX, META_SET_STR_VALUE,
    META_SIGNEDNESS, META_SIMPLE_PRIMARY_KEY, TYPE_BIT, TYPE_BLOB, TYPE_DATE, TYPE_DATETIME,
    TYPE_DATETIME2, TYPE_DECIMAL, TYPE_DOUBLE, TYPE_ENUM, TYPE_FLOAT, TYPE_GEOMETRY, TYPE_INT24,
    TYPE_JSON, TYPE_LONG, TYPE_LONG_BLOB, TYPE_LONGLONG, TYPE_MEDIUM_BLOB, TYPE_NEWDATE,
    TYPE_NEWDECIMAL, TYPE_NULL, TYPE_SET, TYPE_SHORT, TYPE_STRING, TYPE_TIME, TYPE_TIME2,
    TYPE_TIMESTAMP, TYPE_TIMESTAMP2, TYPE_TINY, TYPE_TINY_BLOB, TYPE_VAR_STRING, TYPE_VARCHAR,
    TYPE_VECTOR, TYPE_YEAR, TableMap,
};

use rd::Rd;
/// The snapshot's values written as the binlog's are (`source_snapshot.rs`).
pub(crate) use values::{format_time, fraction, local_seconds};

/// An event's type, the header's fifth byte.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct EventType(pub u8);

#[allow(missing_docs)]
impl EventType {
    pub const UNKNOWN: EventType = EventType(0);
    pub const START_V3: EventType = EventType(1);
    pub const QUERY: EventType = EventType(2);
    pub const STOP: EventType = EventType(3);
    pub const ROTATE: EventType = EventType(4);
    pub const INTVAR: EventType = EventType(5);
    pub const RAND: EventType = EventType(13);
    pub const USER_VAR: EventType = EventType(14);
    pub const FORMAT_DESCRIPTION: EventType = EventType(15);
    pub const XID: EventType = EventType(16);
    pub const TABLE_MAP: EventType = EventType(19);
    pub const WRITE_ROWS_V1: EventType = EventType(23);
    pub const UPDATE_ROWS_V1: EventType = EventType(24);
    pub const DELETE_ROWS_V1: EventType = EventType(25);
    pub const INCIDENT: EventType = EventType(26);
    pub const HEARTBEAT: EventType = EventType(27);
    pub const IGNORABLE: EventType = EventType(28);
    pub const ROWS_QUERY: EventType = EventType(29);
    pub const WRITE_ROWS_V2: EventType = EventType(30);
    pub const UPDATE_ROWS_V2: EventType = EventType(31);
    pub const DELETE_ROWS_V2: EventType = EventType(32);
    pub const GTID: EventType = EventType(33);
    pub const ANONYMOUS_GTID: EventType = EventType(34);
    pub const PREVIOUS_GTIDS: EventType = EventType(35);
    pub const TRANSACTION_CONTEXT: EventType = EventType(36);
    pub const VIEW_CHANGE: EventType = EventType(37);
    pub const XA_PREPARE: EventType = EventType(38);
    pub const PARTIAL_UPDATE_ROWS: EventType = EventType(39);
    pub const TRANSACTION_PAYLOAD: EventType = EventType(40);
    pub const HEARTBEAT_V2: EventType = EventType(41);
    pub const GTID_TAGGED: EventType = EventType(42);

    pub const MARIA_ANNOTATE_ROWS: EventType = EventType(160);
    pub const MARIA_BINLOG_CHECKPOINT: EventType = EventType(161);
    pub const MARIA_GTID: EventType = EventType(162);
    pub const MARIA_GTID_LIST: EventType = EventType(163);
    pub const MARIA_START_ENCRYPTION: EventType = EventType(164);
    pub const MARIA_QUERY_COMPRESSED: EventType = EventType(165);
    pub const MARIA_WRITE_ROWS_COMPRESSED_V1: EventType = EventType(166);
    pub const MARIA_UPDATE_ROWS_COMPRESSED_V1: EventType = EventType(167);
    pub const MARIA_DELETE_ROWS_COMPRESSED_V1: EventType = EventType(168);
    pub const MARIA_WRITE_ROWS_COMPRESSED_V2: EventType = EventType(169);
    pub const MARIA_UPDATE_ROWS_COMPRESSED_V2: EventType = EventType(170);
    pub const MARIA_DELETE_ROWS_COMPRESSED_V2: EventType = EventType(171);

    /// The type's name, as `mysqlbinlog` writes it; `None` for a type this module does not know.
    #[must_use]
    pub fn name(self) -> Option<&'static str> {
        Some(match self.0 {
            0 => "Unknown",
            1 => "Start_v3",
            2 => "Query",
            3 => "Stop",
            4 => "Rotate",
            5 => "Intvar",
            13 => "Rand",
            14 => "User_var",
            15 => "Format_desc",
            16 => "Xid",
            19 => "Table_map",
            23 => "Write_rows_v1",
            24 => "Update_rows_v1",
            25 => "Delete_rows_v1",
            26 => "Incident",
            27 => "Heartbeat",
            28 => "Ignorable",
            29 => "Rows_query",
            30 => "Write_rows",
            31 => "Update_rows",
            32 => "Delete_rows",
            33 => "Gtid",
            34 => "Anonymous_Gtid",
            35 => "Previous_gtids",
            36 => "Transaction_context",
            37 => "View_change",
            38 => "XA_prepare",
            39 => "Update_rows_partial",
            40 => "Transaction_payload",
            41 => "Heartbeat_v2",
            42 => "Gtid_tagged",
            160 => "Annotate_rows",
            161 => "Binlog_checkpoint",
            162 => "Gtid (MariaDB)",
            163 => "Gtid_list",
            164 => "Start_encryption",
            165 => "Query_compressed",
            166 => "Write_rows_compressed_v1",
            167 => "Update_rows_compressed_v1",
            168 => "Delete_rows_compressed_v1",
            169 => "Write_rows_compressed",
            170 => "Update_rows_compressed",
            171 => "Delete_rows_compressed",
            _ => return None,
        })
    }
}

impl fmt::Display for EventType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.name() {
            Some(n) => f.write_str(n),
            None => write!(f, "type {}", self.0),
        }
    }
}

impl fmt::Debug for EventType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// The size of a version 4 event's common header.
pub const HEADER_SIZE: usize = 19;

/// The default of [`Decoder::max_event_size`].
pub const DEFAULT_MAX_EVENT_SIZE: usize = 64 << 20;
/// The default of [`Decoder::max_rows_size`].
pub const DEFAULT_MAX_ROWS_SIZE: usize = 64 << 20;
/// The default of [`Decoder::max_tables`].
pub const DEFAULT_MAX_TABLES: usize = 4096;
/// The most columns a table has, MySQL's limit.
pub const MAX_COLUMNS: usize = 4096;
/// MySQL's limit of a JSON document's depth.
pub(crate) const MAX_JSON_DEPTH: usize = 100;

/// What kind of error decoding met.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    /// An event that does not parse.
    Malformed,
    /// An event whose CRC32 does not match.
    Checksum,
    /// An event, or what it decodes to, past a bound.
    TooLarge,
    /// An event or a value this module does not decode.
    Unsupported,
    /// A rows event whose table map was not seen.
    NoTableMap,
    /// Reading a binlog file failed, as [`std::io::ErrorKind`] says (`UnexpectedEof` for a file
    /// cut inside an event).
    Io(std::io::ErrorKind),
}

impl ErrorKind {
    fn text(self) -> &'static str {
        match self {
            ErrorKind::Malformed => "malformed event",
            ErrorKind::Checksum => "checksum mismatch",
            ErrorKind::TooLarge => "past a bound",
            ErrorKind::Unsupported => "not supported",
            ErrorKind::NoTableMap => "rows event without its table map",
            ErrorKind::Io(_) => "reading",
        }
    }
}

/// Why an event did not decode: its [`ErrorKind`], and what was being decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    kind: ErrorKind,
    msg: String,
}

impl Error {
    pub(crate) fn new(kind: ErrorKind, msg: impl Into<String>) -> Error {
        Error {
            kind,
            msg: msg.into(),
        }
    }

    /// The error's kind.
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        self.kind
    }

    /// The error with `what` before what it says.
    #[must_use]
    pub(crate) fn context(mut self, what: &str) -> Error {
        self.msg = if self.msg.is_empty() {
            what.to_owned()
        } else {
            format!("{what}: {}", self.msg)
        };
        self
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "binlog: {}", self.kind.text())?;
        if !self.msg.is_empty() {
            write!(f, ": {}", self.msg)?;
        }
        Ok(())
    }
}

impl std::error::Error for Error {}

pub(crate) fn malformed(msg: impl Into<String>) -> Error {
    Error::new(ErrorKind::Malformed, msg)
}

pub(crate) fn too_large(msg: impl Into<String>) -> Error {
    Error::new(ErrorKind::TooLarge, msg)
}

pub(crate) fn unsupported(msg: impl Into<String>) -> Error {
    Error::new(ErrorKind::Unsupported, msg)
}

/// An event's common header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Header {
    /// When the statement began, in seconds since the epoch.
    pub timestamp: u32,
    /// The event's type.
    pub event_type: EventType,
    /// The server that wrote it.
    pub server_id: u32,
    /// The event's size, header and checksum included.
    pub size: u32,
    /// The position of the next event in the binlog file; 0 in an event that is not in a file
    /// (an artificial one).
    pub log_pos: u32,
    /// The header's flags.
    pub flags: u16,
}

impl Header {
    /// The common header in `b`'s first [`HEADER_SIZE`] bytes.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Malformed`] when `b` is shorter.
    pub fn parse(b: &[u8]) -> Result<Header, Error> {
        if b.len() < HEADER_SIZE {
            return Err(malformed(format!("a header of {} bytes", b.len())));
        }
        let mut r = Rd::new(b);
        Ok(Header {
            timestamp: r.u32(),
            event_type: EventType(r.u8()),
            server_id: r.u32(),
            size: r.u32(),
            log_pos: r.u32(),
            flags: r.u16(),
        })
    }
}

/// A decoded event: its header and its body.
#[derive(Debug, Clone)]
pub struct Event {
    /// The common header.
    pub header: Header,
    /// The body, decoded.
    pub body: Body,
}

/// An event's body, by its type.
#[derive(Debug, Clone)]
pub enum Body {
    /// `Format_desc`.
    FormatDescription(FormatDescription),
    /// `Rotate`.
    Rotate(Rotate),
    /// `Xid`.
    Xid(Xid),
    /// `Query` and MariaDB's `Query_compressed`.
    Query(Query),
    /// MySQL's `Rows_query` and MariaDB's `Annotate_rows`.
    RowsQuery(RowsQuery),
    /// `Heartbeat` and `Heartbeat_v2`.
    Heartbeat(Heartbeat),
    /// `Gtid`, `Anonymous_Gtid` and `Gtid_tagged`.
    Gtid(Gtid),
    /// `Previous_gtids`.
    PreviousGtids(PreviousGtids),
    /// MariaDB's `Gtid`.
    MariaGtid(MariaGtid),
    /// MariaDB's `Gtid_list`.
    MariaGtidList(MariaGtidList),
    /// MariaDB's `Binlog_checkpoint`.
    BinlogCheckpoint(BinlogCheckpoint),
    /// `Table_map`, as the decoder keeps it (completed by [`Decoder::on_table_map`]).
    TableMap(Arc<TableMap>),
    /// The rows events, every version, MariaDB's compressed ones and MySQL's partial updates.
    Rows(Rows),
    /// `Transaction_payload`, its events decoded.
    Payload(Payload),
    /// An event this module does not decode further: the body's bytes (`Intvar`, `Rand`,
    /// `User_var`, `Stop`, `Incident`, `Ignorable`, `XA_prepare`, a view change,
    /// `Start_encryption`, an old rows event and any type it does not know).
    Unknown(Vec<u8>),
}

/// The checksum algorithm of a format description: none.
pub const CHECKSUM_OFF: u8 = 0;
/// The checksum algorithm of a format description: CRC32.
pub const CHECKSUM_CRC32: u8 = 1;
/// The checksum algorithm of a server older than checksums.
pub const CHECKSUM_UNDEFINED: u8 = 255;

/// The first event of a binlog file and of a replica's stream; it tells the server, the headers'
/// lengths and whether events carry a CRC32.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FormatDescription {
    /// The binlog's version, 4.
    pub binlog_version: u16,
    /// The server's version.
    pub server_version: String,
    /// When the file was created.
    pub create_timestamp: u32,
    /// The length of an event's header.
    pub header_length: u8,
    /// The length of each event type's post-header, by type - 1.
    pub post_header_lengths: Vec<u8>,
    /// The algorithm of every event after it, the description itself included:
    /// [`CHECKSUM_OFF`], [`CHECKSUM_CRC32`], or [`CHECKSUM_UNDEFINED`] for a server older than
    /// checksums.
    pub checksum: u8,
}

impl FormatDescription {
    /// Whether the server is MariaDB.
    #[must_use]
    pub fn mariadb(&self) -> bool {
        self.server_version.to_ascii_lowercase().contains("mariadb")
    }
}

/// The post-header length of type `t` in `fd`, `def` when it has none for it.
pub(crate) fn post_header(fd: Option<&FormatDescription>, t: EventType, def: usize) -> usize {
    fd.and_then(|fd| {
        usize::from(t.0)
            .checked_sub(1)
            .and_then(|i| fd.post_header_lengths.get(i))
    })
    .map_or(def, |n| usize::from(*n))
}

/// The hook [`Decoder::on_table_map`] holds.
pub type TableMapHook = Box<dyn FnMut(&mut TableMap) + Send>;

/// Decodes the events of one stream or file, in order.
pub struct Decoder {
    /// Bounds an event; zero is [`DEFAULT_MAX_EVENT_SIZE`].
    pub max_event_size: usize,
    /// Bounds the values of one rows event, reckoned as the sync role reckons a record (32 bytes
    /// a value, and its text); the bound is twice the event's size when that is more. Zero is
    /// [`DEFAULT_MAX_ROWS_SIZE`].
    pub max_rows_size: usize,
    /// Bounds the table maps kept; past it, they are all forgotten, as each transaction carries
    /// the maps of its rows. Zero is [`DEFAULT_MAX_TABLES`].
    pub max_tables: usize,
    /// The zone of DATETIME values, which have none; `None` is UTC. TIMESTAMP values are
    /// instants, in UTC.
    pub location: Option<Zone>,
    /// When set, called with each table map decoded, before any rows event after it: the place
    /// to complete its columns (see [`Column`]), also for the table maps inside a transaction
    /// payload, whose rows are decoded in the same [`Decoder::decode`].
    pub on_table_map: Option<TableMapHook>,

    fd: Option<FormatDescription>,
    checksum: bool,
    tables: HashMap<u64, Arc<TableMap>>,
}

impl fmt::Debug for Decoder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Decoder")
            .field("max_event_size", &self.max_event_size)
            .field("max_rows_size", &self.max_rows_size)
            .field("max_tables", &self.max_tables)
            .field("location", &self.location)
            .field("on_table_map", &self.on_table_map.is_some())
            .field("fd", &self.fd)
            .field("checksum", &self.checksum)
            .field("tables", &self.tables.len())
            .finish()
    }
}

impl Default for Decoder {
    fn default() -> Self {
        Decoder::new()
    }
}

impl Decoder {
    /// A decoder with the default bounds.
    #[must_use]
    pub fn new() -> Decoder {
        Decoder {
            max_event_size: 0,
            max_rows_size: 0,
            max_tables: 0,
            location: None,
            on_table_map: None,
            fd: None,
            checksum: false,
            tables: HashMap::new(),
        }
    }

    /// Tells the decoder whether the events before the stream's format description carry a
    /// CRC32: a replica's stream starts with an artificial rotate, which does when the replica
    /// asked for checksums (`@source_binlog_checksum`). The format description sets it after.
    pub fn set_checksum(&mut self, on: bool) {
        self.checksum = on;
    }

    /// The last format description decoded, `None` before one.
    #[must_use]
    pub fn format_description(&self) -> Option<&FormatDescription> {
        self.fd.as_ref()
    }

    /// The table map of `id`, `None` if none was decoded (or it was forgotten).
    #[must_use]
    pub fn table(&self, id: u64) -> Option<&Arc<TableMap>> {
        self.tables.get(&id)
    }

    pub(crate) fn max_event(&self) -> usize {
        if self.max_event_size > 0 {
            self.max_event_size
        } else {
            DEFAULT_MAX_EVENT_SIZE
        }
    }

    pub(crate) fn max_rows(&self) -> usize {
        if self.max_rows_size > 0 {
            self.max_rows_size
        } else {
            DEFAULT_MAX_ROWS_SIZE
        }
    }

    fn max_tables(&self) -> usize {
        if self.max_tables > 0 {
            self.max_tables
        } else {
            DEFAULT_MAX_TABLES
        }
    }

    /// A copy of the decoder's state, without its hook: for the tests, which decode a changed
    /// event from the same point many times.
    #[cfg(test)]
    pub(crate) fn clone_state(&self) -> Decoder {
        Decoder {
            max_event_size: self.max_event_size,
            max_rows_size: self.max_rows_size,
            max_tables: self.max_tables,
            location: self.location.clone(),
            on_table_map: None,
            fd: self.fd.clone(),
            checksum: self.checksum,
            tables: self.tables.clone(),
        }
    }

    /// Decodes one whole event, `b`, its header and its checksum included. `b` is not kept.
    ///
    /// # Errors
    ///
    /// An event that does not parse ([`ErrorKind::Malformed`]), whose checksum does not match,
    /// past a bound, not supported, or of rows whose table map was not seen.
    pub fn decode(&mut self, b: &[u8]) -> Result<Event, Error> {
        let h = Header::parse(b)?;
        let t = h.event_type;
        if rd::size(u64::from(h.size)) != b.len() {
            return Err(malformed(format!(
                "{t} event of {} bytes says {}",
                b.len(),
                h.size
            )));
        }
        if b.len() > self.max_event() {
            return Err(too_large(format!(
                "a {t} event of {} bytes, past MaxEventSize {}",
                b.len(),
                self.max_event()
            )));
        }
        let mut hl = HEADER_SIZE;
        if let Some(fd) = &self.fd {
            hl = hl.max(usize::from(fd.header_length));
        }
        if t == EventType::FORMAT_DESCRIPTION {
            hl = HEADER_SIZE;
        }
        if b.len() < hl {
            return Err(malformed(format!(
                "{t} event of {} bytes, shorter than its header",
                b.len()
            )));
        }
        if t == EventType::FORMAT_DESCRIPTION {
            let fd = parse_format_description(b)?;
            self.checksum = fd.checksum == CHECKSUM_CRC32;
            self.fd = Some(fd.clone());
            return Ok(Event {
                header: h,
                body: Body::FormatDescription(fd),
            });
        }
        let body = if self.checksum {
            check_crc(b, hl)?
        } else {
            b.get(hl..).unwrap_or_default()
        };
        let body = self.decode_body(&h, body)?;
        Ok(Event { header: h, body })
    }

    fn decode_body(&mut self, h: &Header, body: &[u8]) -> Result<Body, Error> {
        let t = h.event_type;
        Ok(match t {
            EventType::ROTATE => {
                let mut r = Rd::new(body);
                let position = r.u64();
                let next_file = rd::text(r.rest());
                if r.bad {
                    return Err(malformed("rotate event"));
                }
                Body::Rotate(Rotate {
                    position,
                    next_file,
                })
            }
            EventType::XID => {
                let mut r = Rd::new(body);
                let xid = r.u64();
                if r.bad {
                    return Err(malformed("xid event"));
                }
                Body::Xid(Xid { xid })
            }
            EventType::QUERY | EventType::MARIA_QUERY_COMPRESSED => {
                Body::Query(self.decode_query(t, body)?)
            }
            EventType::TABLE_MAP => Body::TableMap(self.decode_table_map(body)?),
            EventType::WRITE_ROWS_V1
            | EventType::UPDATE_ROWS_V1
            | EventType::DELETE_ROWS_V1
            | EventType::WRITE_ROWS_V2
            | EventType::UPDATE_ROWS_V2
            | EventType::DELETE_ROWS_V2
            | EventType::PARTIAL_UPDATE_ROWS
            | EventType::MARIA_WRITE_ROWS_COMPRESSED_V1
            | EventType::MARIA_UPDATE_ROWS_COMPRESSED_V1
            | EventType::MARIA_DELETE_ROWS_COMPRESSED_V1
            | EventType::MARIA_WRITE_ROWS_COMPRESSED_V2
            | EventType::MARIA_UPDATE_ROWS_COMPRESSED_V2
            | EventType::MARIA_DELETE_ROWS_COMPRESSED_V2 => Body::Rows(self.decode_rows(t, body)?),
            EventType::GTID | EventType::ANONYMOUS_GTID => {
                Body::Gtid(events::decode_gtid(t, body)?)
            }
            EventType::GTID_TAGGED => Body::Gtid(events::decode_tagged_gtid(body)?),
            EventType::PREVIOUS_GTIDS => Body::PreviousGtids(events::decode_previous_gtids(body)?),
            EventType::HEARTBEAT => Body::Heartbeat(Heartbeat {
                log_file: rd::text(body),
                position: u64::from(h.log_pos),
            }),
            EventType::HEARTBEAT_V2 => Body::Heartbeat(events::decode_heartbeat_v2(body)?),
            EventType::ROWS_QUERY => {
                // A length byte, which a long query overflows, then the query.
                let Some((_, sql)) = body.split_first() else {
                    return Err(malformed("rows query event"));
                };
                Body::RowsQuery(RowsQuery { sql: rd::text(sql) })
            }
            EventType::MARIA_ANNOTATE_ROWS => Body::RowsQuery(RowsQuery {
                sql: rd::text(body),
            }),
            EventType::MARIA_GTID => Body::MariaGtid(events::decode_maria_gtid(h, body)?),
            EventType::MARIA_GTID_LIST => {
                Body::MariaGtidList(events::decode_maria_gtid_list(body)?)
            }
            EventType::MARIA_BINLOG_CHECKPOINT => {
                let mut r = Rd::new(body);
                let n = r.u32();
                let f = r.take(rd::size(u64::from(n)));
                if r.bad {
                    return Err(malformed("binlog checkpoint event"));
                }
                Body::BinlogCheckpoint(BinlogCheckpoint { file: rd::text(f) })
            }
            EventType::TRANSACTION_PAYLOAD => Body::Payload(self.decode_payload(body)?),
            _ => Body::Unknown(body.to_vec()),
        })
    }
}

/// Checks the CRC32 at the end of event `b` and returns its body, after the header of `hl`
/// bytes, without it.
fn check_crc(b: &[u8], hl: usize) -> Result<&[u8], Error> {
    let short = || {
        malformed(format!(
            "an event of {} bytes, too short for its checksum",
            b.len()
        ))
    };
    if b.len() < hl.checked_add(4).ok_or_else(short)? {
        return Err(short());
    }
    let n = b.len().checked_sub(4).ok_or_else(short)?;
    let (data, sum) = b.split_at_checked(n).ok_or_else(short)?;
    let want = u32::from_le_bytes(<[u8; 4]>::try_from(sum).map_err(|_| short())?);
    if akio_crypto::crc::crc32(data) != want {
        let t = EventType(b.get(4).copied().unwrap_or_default());
        return Err(Error::new(ErrorKind::Checksum, format!("{t} event")));
    }
    data.get(hl..).ok_or_else(short)
}

fn parse_format_description(b: &[u8]) -> Result<FormatDescription, Error> {
    let mut r = Rd::new(b.get(HEADER_SIZE..).unwrap_or_default());
    let binlog_version = r.u16();
    let ver = r.take(50);
    let create_timestamp = r.u32();
    let header_length = r.u8();
    if r.bad || binlog_version != 4 || usize::from(header_length) < HEADER_SIZE {
        return Err(malformed(format!(
            "format description (binlog version {binlog_version}, header length {header_length})"
        )));
    }
    let ver = ver.split(|c| *c == 0).next().unwrap_or_default();
    let server_version = rd::text(ver);
    let mut rest = r.rest();
    let mut checksum = CHECKSUM_UNDEFINED;
    if has_checksum_alg(&server_version) {
        // The algorithm's byte and the CRC's four bytes end it, whether checksums are on or not.
        let Some((head, tail)) = rest.split_at_checked(rest.len().saturating_sub(5)) else {
            return Err(malformed("format description without its checksum"));
        };
        if tail.len() < 5 {
            return Err(malformed("format description without its checksum"));
        }
        checksum = tail.first().copied().unwrap_or_default();
        if checksum == CHECKSUM_CRC32 {
            check_crc(b, HEADER_SIZE)?;
        }
        rest = head;
    }
    Ok(FormatDescription {
        binlog_version,
        server_version,
        create_timestamp,
        header_length,
        post_header_lengths: rest.to_vec(),
        checksum,
    })
}

/// Whether a server of version `v` writes a checksum algorithm in its format description:
/// MySQL from 5.6.1, every MariaDB this module reads (MariaDB's versions are 5.5 or 10 and later;
/// 5.5's is a 5.3+ that has it too).
pub(crate) fn has_checksum_alg(v: &str) -> bool {
    let mut n = [0u64; 3];
    let mut s = v.as_bytes();
    for x in &mut n {
        let j = s.iter().take_while(|c| c.is_ascii_digit()).count();
        let (digits, rest) = s.split_at(j);
        // Go's Atoi: past the range (or none) is 0.
        *x = std::str::from_utf8(digits)
            .ok()
            .and_then(|d| d.parse().ok())
            .unwrap_or(0);
        s = rest;
        match s.split_first() {
            Some((b'.', rest)) => s = rest,
            _ => break,
        }
    }
    let [a, b, c] = n;
    if v.to_ascii_lowercase().contains("mariadb") {
        return a > 5 || a == 5 && b >= 3;
    }
    a.saturating_mul(10000)
        .saturating_add(b.saturating_mul(100))
        .saturating_add(c)
        >= 50601
}
