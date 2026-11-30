//! Frames, messages and batches (fit's `frame.go`). A frame is its total size, the size of its
//! command, the command, and, for SEND and MESSAGE, the payload: a magic number, a CRC-32C of
//! what follows it, the metadata's size, the metadata and the message's bytes. MESSAGE may start
//! its payload with the broker's entry metadata, under a magic number of its own. Compression is
//! akio's: LZ4 raw blocks (`akio-lz4`), zlib (`akio-deflate`), zstd (`akio-zstd`) and raw
//! snappy (`akio-snappy`), each decompression bounded before it allocates.

use std::fmt;

use akio_crypto::base64::STANDARD;
use akio_crypto::crc::crc32c;

use super::commands::{KeyValue, MessageId, properties};
use super::errors::{Error, Kind};
use super::proto::{Pb, PbReader};

const MAGIC_CRC32C: u16 = 0x0e01;
const MAGIC_BROKER_ENTRY: u16 = 0x0e02;
/// What a frame may take beyond its message: the command and the metadata.
pub(crate) const FRAME_OVERHEAD: usize = 10 << 10;
/// The broker's `maxMessageSize` until `CONNECTED` says otherwise.
pub(crate) const DEFAULT_MAX_MESSAGE: usize = 5 << 20;
/// The most bytes a batched message's metadata may take.
const MAX_BATCH_META_SIZE: usize = 1 << 20;

fn be32(b: &[u8]) -> Option<usize> {
    b.get(..4)
        .and_then(|h| h.try_into().ok())
        .map(u32::from_be_bytes)
        .and_then(|n| usize::try_from(n).ok())
}

fn be16(b: &[u8]) -> Option<u16> {
    b.get(..2)
        .and_then(|h| h.try_into().ok())
        .map(u16::from_be_bytes)
}

fn put32(b: &mut Vec<u8>, n: usize) {
    b.extend_from_slice(&u32::try_from(n).unwrap_or(u32::MAX).to_be_bytes());
}

/// A frame of `cmd`, with no payload.
pub(crate) fn frame(cmd: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(cmd.len().saturating_add(8));
    put32(&mut b, cmd.len().saturating_add(4));
    put32(&mut b, cmd.len());
    b.extend_from_slice(cmd);
    b
}

/// A frame of `cmd` with `meta` and `payload`, checksummed.
pub(crate) fn payload_frame(cmd: &[u8], meta: &[u8], payload: &[u8]) -> Vec<u8> {
    let total = 4usize
        .saturating_add(cmd.len())
        .saturating_add(10)
        .saturating_add(meta.len())
        .saturating_add(payload.len());
    let mut b = Vec::with_capacity(total.saturating_add(4));
    put32(&mut b, total);
    put32(&mut b, cmd.len());
    b.extend_from_slice(cmd);
    b.extend_from_slice(&MAGIC_CRC32C.to_be_bytes());
    let at = b.len();
    b.extend_from_slice(&[0; 4]);
    put32(&mut b, meta.len());
    b.extend_from_slice(meta);
    b.extend_from_slice(payload);
    let sum = crc32c(b.get(at.saturating_add(4)..).unwrap_or_default());
    if let Some(s) = b.get_mut(at..at.saturating_add(4)) {
        s.copy_from_slice(&sum.to_be_bytes());
    }
    b
}

/// A frame read: its command, and what follows the command.
pub(crate) type RawFrame = (Vec<u8>, Vec<u8>);

/// The frame at the start of `buf`, of at most `max` bytes, and the bytes it took; `None` while
/// it is not all there.
///
/// # Errors
///
/// A frame past `max`, or one whose command is larger than the frame.
pub(crate) fn parse_frame(buf: &[u8], max: usize) -> Result<Option<(RawFrame, usize)>, String> {
    let Some(total) = be32(buf) else {
        return Ok(None);
    };
    if total < 4 || total > max {
        return Err(format!(
            "pulsar: a malformed frame: {total} bytes, past the bound of {max}"
        ));
    }
    let Some(body) = buf.get(4..total.saturating_add(4)) else {
        return Ok(None);
    };
    let n = be32(body).unwrap_or(usize::MAX);
    if n > total.saturating_sub(4) {
        return Err(format!(
            "pulsar: a malformed frame: a command of {n} bytes in a frame of {total}"
        ));
    }
    let cmd = body.get(4..n.saturating_add(4)).unwrap_or_default();
    let rest = body.get(n.saturating_add(4)..).unwrap_or_default();
    Ok(Some((
        (cmd.to_vec(), rest.to_vec()),
        total.saturating_add(4),
    )))
}

/// Checks a payload's checksum and splits it into the message's metadata and its bytes.
pub(crate) fn split_payload(p: &[u8]) -> Result<(&[u8], &[u8]), Error> {
    let mut p = p;
    if p.len() >= 6 && be16(p) == Some(MAGIC_BROKER_ENTRY) {
        let n = be32(p.get(2..).unwrap_or_default()).unwrap_or(usize::MAX);
        if n > p.len().saturating_sub(6) {
            return Err(Error::frame("broker entry metadata"));
        }
        p = p.get(n.saturating_add(6)..).unwrap_or_default();
    }
    if p.len() >= 2 && be16(p) == Some(MAGIC_CRC32C) {
        if p.len() < 6 {
            return Err(Error::frame("a cut checksum"));
        }
        let rest = p.get(6..).unwrap_or_default();
        if Some(crc32c(rest))
            != p.get(2..6)
                .and_then(|s| s.try_into().ok())
                .map(u32::from_be_bytes)
        {
            return Err(Error::frame("the checksum does not match"));
        }
        p = rest;
    }
    let Some(n) = be32(p) else {
        return Err(Error::frame("no metadata"));
    };
    if n > p.len().saturating_sub(4) {
        return Err(Error::frame(format!("metadata of {n} bytes")));
    }
    let end = n.saturating_add(4);
    Ok((
        p.get(4..end).unwrap_or_default(),
        p.get(end..).unwrap_or_default(),
    ))
}

/// How a message's bytes are compressed, as Pulsar numbers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Compression {
    /// None.
    #[default]
    None,
    /// LZ4, a raw block.
    Lz4,
    /// zlib.
    Zlib,
    /// zstd.
    Zstd,
    /// Snappy, raw.
    Snappy,
    /// A compression the client does not know, by its number.
    Unknown(i32),
}

const NAMES: [&str; 5] = ["none", "lz4", "zlib", "zstd", "snappy"];

impl Compression {
    fn of(n: i64) -> Compression {
        match n {
            0 => Compression::None,
            1 => Compression::Lz4,
            2 => Compression::Zlib,
            3 => Compression::Zstd,
            4 => Compression::Snappy,
            n => Compression::Unknown(i32::try_from(n).unwrap_or(i32::MAX)),
        }
    }

    fn wire(self) -> i64 {
        match self {
            Compression::None => 0,
            Compression::Lz4 => 1,
            Compression::Zlib => 2,
            Compression::Zstd => 3,
            Compression::Snappy => 4,
            Compression::Unknown(n) => i64::from(n),
        }
    }

    /// A compression's name: `none` (or empty), `lz4`, `zlib`, `zstd` or `snappy`, in any case.
    ///
    /// # Errors
    ///
    /// Another name.
    pub fn parse(s: &str) -> Result<Compression, String> {
        if s.is_empty() {
            return Ok(Compression::None);
        }
        NAMES
            .iter()
            .position(|n| n.eq_ignore_ascii_case(s))
            .map(|i| Compression::of(i64::try_from(i).unwrap_or(-1)))
            .ok_or_else(|| {
                format!("pulsar: unknown compression {s:?} (none, lz4, zlib, zstd, snappy)")
            })
    }
}

impl fmt::Display for Compression {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Compression::Unknown(n) => write!(f, "compression({n})"),
            c => f.write_str(
                usize::try_from(c.wire())
                    .ok()
                    .and_then(|i| NAMES.get(i))
                    .copied()
                    .unwrap_or("?"),
            ),
        }
    }
}

/// `src` compressed with `c`.
pub(crate) fn compress(c: Compression, src: &[u8]) -> Vec<u8> {
    match c {
        Compression::Lz4 => akio_lz4::compress_block(src),
        Compression::Zlib => akio_deflate::compress(
            akio_deflate::Format::Zlib,
            akio_deflate::Level::DEFAULT,
            src,
        ),
        Compression::Zstd => akio_zstd::compress(akio_zstd::Level::DEFAULT, src),
        Compression::Snappy => akio_snappy::compress(src),
        Compression::None | Compression::Unknown(_) => src.to_vec(),
    }
}

/// `src` decompressed with `c`, which must come to `size` bytes, no more than `limit`: nothing
/// past `size` is allocated.
pub(crate) fn decompress(
    c: Compression,
    src: &[u8],
    size: usize,
    limit: usize,
) -> Result<Vec<u8>, Error> {
    if c == Compression::None {
        return Ok(src.to_vec());
    }
    if size > limit {
        return Err(Error::new(
            Kind::TooLarge,
            format!("pulsar: a message of {size} bytes decompressed, past the bound of {limit}"),
        ));
    }
    let out = match c {
        Compression::Lz4 => akio_lz4::decompress_block(src, size).map_err(|e| e.to_string()),
        Compression::Zlib => akio_deflate::decompress(akio_deflate::Format::Zlib, src, size)
            .map_err(|e| e.to_string()),
        Compression::Zstd => akio_zstd::decompress(src, size).map_err(|e| e.to_string()),
        Compression::Snappy => akio_snappy::decompress(src, size).map_err(|e| e.to_string()),
        Compression::None | Compression::Unknown(_) => {
            return Err(Error::new(
                Kind::Unsupported,
                format!("pulsar: unsupported message: {c}"),
            ));
        }
    };
    match out {
        Ok(o) if o.len() == size => Ok(o),
        Ok(_) => Err(Error::other(format!(
            "pulsar: {c}: the size it decompresses to is not the one its metadata says"
        ))),
        Err(e) => Err(Error::other(format!("pulsar: {c}: {e}"))),
    }
}

/// A message's MessageMetadata, or a batched message's SingleMessageMetadata: the fields the
/// client reads and writes of each.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Metadata {
    pub(crate) producer_name: String,
    pub(crate) sequence_id: u64,
    pub(crate) publish_time: u64,
    pub(crate) properties: Vec<KeyValue>,
    pub(crate) partition_key: String,
    pub(crate) has_key: bool,
    pub(crate) key_b64: bool,
    pub(crate) compression: Compression,
    pub(crate) uncompressed_size: u32,
    pub(crate) num_messages: i32,
    pub(crate) batched: bool,
    pub(crate) event_time: u64,
    pub(crate) ordering_key: Vec<u8>,
    pub(crate) null_value: bool,
    pub(crate) highest_sequence_id: u64,
    pub(crate) encrypted: bool,
    pub(crate) chunks: i32,
    pub(crate) marker: bool,
    // A batched message's.
    pub(crate) payload_size: i32,
    pub(crate) compacted_out: bool,
}

impl Metadata {
    /// Writes it as a MessageMetadata.
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut b = Pb::new()
            .str(1, &self.producer_name)
            .uint(2, self.sequence_id)
            .uint(3, self.publish_time);
        b = properties(b, 4, &self.properties);
        if self.compression != Compression::None {
            b = b
                .int(8, self.compression.wire())
                .uint(9, u64::from(self.uncompressed_size));
        }
        b = b.int(11, i64::from(self.num_messages));
        b.uint(24, self.highest_sequence_id).0
    }

    /// Writes it as a SingleMessageMetadata.
    pub(crate) fn encode_single(&self) -> Vec<u8> {
        let mut b = properties(Pb::new(), 1, &self.properties);
        if self.has_key {
            b = b.str(2, &self.partition_key);
            if self.key_b64 {
                b = b.bool(6, true);
            }
        }
        b = b.int(3, i64::from(self.payload_size));
        if self.event_time > 0 {
            b = b.uint(5, self.event_time);
        }
        b = b.uint(8, self.sequence_id);
        if self.null_value {
            b = b.bool(9, true);
        }
        b.0
    }

    pub(crate) fn decode(b: &[u8], single: bool) -> Result<Metadata, Error> {
        let mut m = Metadata {
            num_messages: 1,
            ..Metadata::default()
        };
        let mut r = PbReader::new(b);
        while let Some(f) = r.field() {
            let f = if single { f.saturating_add(1000) } else { f };
            match f {
                1 => m.producer_name = r.str(),
                2 => m.sequence_id = r.uint(),
                3 => m.publish_time = r.uint(),
                4 | 1001 => m.properties.push(KeyValue::decode(r.bytes())?),
                6 | 1002 => {
                    m.partition_key = r.str();
                    m.has_key = true;
                }
                8 => m.compression = Compression::of(r.int()),
                9 => m.uncompressed_size = u32::try_from(r.uint()).unwrap_or(u32::MAX),
                11 => {
                    m.num_messages = r.int32();
                    m.batched = true;
                }
                12 | 1005 => m.event_time = r.uint(),
                13 => {
                    m.encrypted = true;
                    r.skip();
                }
                17 | 1006 => m.key_b64 = r.uint() != 0,
                18 | 1007 => m.ordering_key = r.bytes().to_vec(),
                20 => {
                    m.marker = true;
                    r.skip();
                }
                25 | 1009 => m.null_value = r.uint() != 0,
                27 => m.chunks = r.int32(),
                1003 => m.payload_size = r.int32(),
                1004 => m.compacted_out = r.uint() != 0,
                1008 => m.sequence_id = r.uint(),
                _ => r.skip(),
            }
        }
        r.check()?;
        Ok(m)
    }
}

/// A message read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Message {
    /// Its ID.
    pub id: MessageId,
    /// Its partition key, `None` when it has none; a key written in base64 (bytes) is decoded.
    pub key: Option<Vec<u8>>,
    /// Its ordering key, empty when none.
    pub ordering_key: Vec<u8>,
    /// Its bytes; `None` for a message with a null value, a compacted topic's delete.
    pub payload: Option<Vec<u8>>,
    /// Its properties.
    pub properties: Vec<KeyValue>,
    /// When it was published, in milliseconds since 1970; 0 when unknown.
    pub publish_time: u64,
    /// Its event time, in milliseconds since 1970; 0 when it has none.
    pub event_time: u64,
    /// The producer that sent it.
    pub producer_name: String,
    /// Its sequence ID.
    pub sequence_id: u64,
    /// How many times it was delivered before.
    pub redelivery: u32,
}

/// A message to send.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProducerMessage {
    /// The partition key, none when `None`. Bytes not valid as UTF-8 are sent in base64, as the
    /// Java client sends a key of bytes.
    pub key: Option<Vec<u8>>,
    /// Its bytes.
    pub payload: Vec<u8>,
    /// A null value, a compacted topic's delete: `payload` is not sent.
    pub null: bool,
    /// Its properties.
    pub properties: Vec<KeyValue>,
    /// Its event time, in milliseconds since 1970; 0 for none.
    pub event_time: u64,
}

/// `msgs` as a batch's payload, numbered from `seq`.
pub(crate) fn build_batch(msgs: &[ProducerMessage], seq: u64) -> Vec<u8> {
    let mut b = Vec::new();
    for (i, m) in msgs.iter().enumerate() {
        let payload: &[u8] = if m.null { &[] } else { &m.payload };
        let mut sm = Metadata {
            properties: m.properties.clone(),
            payload_size: i32::try_from(payload.len()).unwrap_or(i32::MAX),
            sequence_id: seq.wrapping_add(u64::try_from(i).unwrap_or(0)),
            null_value: m.null,
            event_time: m.event_time,
            ..Metadata::default()
        };
        if let Some(k) = &m.key {
            sm.has_key = true;
            (sm.partition_key, sm.key_b64) = key_string(k);
        }
        let meta = sm.encode_single();
        put32(&mut b, meta.len());
        b.extend_from_slice(&meta);
        b.extend_from_slice(payload);
    }
    b
}

/// A key as a partition key: as it is when it is UTF-8, in base64 otherwise (and true).
#[must_use]
pub fn key_string(k: &[u8]) -> (String, bool) {
    match std::str::from_utf8(k) {
        Ok(s) => (s.to_owned(), false),
        Err(_) => (STANDARD.encode(k), true),
    }
}

/// A partition key, decoded when it is in base64.
fn key_bytes(s: &str, b64: bool) -> Vec<u8> {
    if b64 {
        if let Ok(b) = STANDARD.decode(s) {
            return b;
        }
    }
    s.as_bytes().to_vec()
}

/// The messages of an entry's payload: one, or each of its batch's, the compacted-out ones left
/// out.
pub(crate) fn unbatch(mut id: MessageId, m: &Metadata, data: &[u8]) -> Result<Vec<Message>, Error> {
    let one = |sm: &Metadata, payload: &[u8], id: MessageId| -> Message {
        Message {
            id,
            key: sm.has_key.then(|| key_bytes(&sm.partition_key, sm.key_b64)),
            ordering_key: sm.ordering_key.clone(),
            payload: (!sm.null_value).then(|| payload.to_vec()),
            properties: sm.properties.clone(),
            publish_time: m.publish_time,
            event_time: sm.event_time,
            producer_name: m.producer_name.clone(),
            sequence_id: sm.sequence_id,
            redelivery: 0,
        }
    };
    if !m.batched {
        id.batch_index = -1;
        return Ok(vec![one(m, data, id)]);
    }
    let n = usize::try_from(m.num_messages).unwrap_or(0);
    if n == 0 || n > data.len() {
        return Err(Error::frame(format!(
            "a batch of {} messages in {} bytes",
            m.num_messages,
            data.len()
        )));
    }
    let mut out = Vec::with_capacity(n);
    id.batch_size = m.num_messages;
    let mut data = data;
    for i in 0..m.num_messages {
        let Some(len) = be32(data) else {
            return Err(Error::frame("a cut batch"));
        };
        if len > data.len().saturating_sub(4) || len > MAX_BATCH_META_SIZE {
            return Err(Error::frame(format!(
                "a batched message's metadata of {len} bytes"
            )));
        }
        let end = len.saturating_add(4);
        let sm = Metadata::decode(data.get(4..end).unwrap_or_default(), true)?;
        data = data.get(end..).unwrap_or_default();
        let size = usize::try_from(sm.payload_size)
            .ok()
            .filter(|s| *s <= data.len());
        let Some(size) = size else {
            return Err(Error::frame(format!(
                "a batched message of {} bytes",
                sm.payload_size
            )));
        };
        let payload = data.get(..size).unwrap_or_default();
        data = data.get(size..).unwrap_or_default();
        if sm.compacted_out {
            continue;
        }
        id.batch_index = i;
        out.push(one(&sm, payload, id));
    }
    Ok(out)
}
