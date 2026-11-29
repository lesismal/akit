//! Record batches of magic 2 (fit's `batch.go`): written with their CRC-32C and codec, and read
//! from a fetch's record set, control batches and read committed's aborted transactions dropped.

use std::collections::HashSet;

use akit_sync::Time;

use super::compress::{self, Compression};
use super::encoding::{Decoder, Encoder, SHORT};

/// A record's header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// Its key.
    pub key: String,
    /// Its value; `None` is null.
    pub value: Option<Vec<u8>>,
}

/// A Kafka record. `key` and `value` may be `None` (a null key, a tombstone). A record read by
/// a fetch has its offset; its timestamp is the producer's, or the broker's for a topic with
/// `LogAppendTime`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KRecord {
    /// The key.
    pub key: Option<Vec<u8>>,
    /// The value.
    pub value: Option<Vec<u8>>,
    /// The headers.
    pub headers: Vec<Header>,
    /// Milliseconds since 1970; `None` for now, when produced.
    pub timestamp: Option<i64>,
    /// The offset, read.
    pub offset: i64,
}

impl KRecord {
    /// The timestamp as a [`Time`].
    #[must_use]
    pub fn time(&self) -> Option<Time> {
        let ms = self.timestamp?;
        Some(Time::utc(
            ms.div_euclid(1000),
            u32::try_from(ms.rem_euclid(1000))
                .unwrap_or(0)
                .saturating_mul(1_000_000),
        ))
    }
}

const ATTR_COMPRESSION: i16 = 0x07;
const ATTR_LOG_APPEND_TIME: i16 = 0x08;
const ATTR_TRANSACTIONAL: i16 = 0x10;
const ATTR_CONTROL: i16 = 0x20;

/// The bytes of a batch before its records.
pub(crate) const BATCH_HEADER_LEN: usize = 61;

fn now_ms() -> i64 {
    let t = Time::now();
    t.secs
        .saturating_mul(1000)
        .saturating_add(i64::from(t.nanos / 1_000_000))
}

/// Appends `recs` as one record batch, its base offset 0 (the broker assigns offsets), no
/// producer ID (the client is not idempotent), compressed with `codec`; records without a
/// timestamp get now.
///
/// # Errors
///
/// No records, or a codec akit cannot write.
pub fn append_batch(
    dst: &mut Vec<u8>,
    recs: &[KRecord],
    codec: Compression,
    level: i32,
) -> Result<(), String> {
    let Some(first_rec) = recs.first() else {
        return Err("kafka: a batch of no records".to_owned());
    };
    let now = now_ms();
    let ts = |r: &KRecord| r.timestamp.unwrap_or(now);
    let first = ts(first_rec);
    let mut max_ts = first;
    let mut body = Encoder::default();
    for (i, r) in recs.iter().enumerate() {
        let t = ts(r);
        max_ts = max_ts.max(t);
        let mut rec = Encoder::default();
        rec.int8(0);
        rec.varint(t.saturating_sub(first));
        rec.varint(i64::try_from(i).unwrap_or(i64::MAX));
        rec.varbytes(r.key.as_deref());
        rec.varbytes(r.value.as_deref());
        rec.varint(i64::try_from(r.headers.len()).unwrap_or(0));
        for h in &r.headers {
            rec.varint(i64::try_from(h.key.len()).unwrap_or(0));
            rec.b.extend_from_slice(h.key.as_bytes());
            rec.varbytes(h.value.as_deref());
        }
        body.varint(i64::try_from(rec.b.len()).unwrap_or(0));
        body.b.extend_from_slice(&rec.b);
    }
    let records = if codec == Compression::None {
        body.b
    } else {
        compress::compress(codec, level, &body.b)?
    };
    let start = dst.len();
    let mut e = Encoder {
        b: std::mem::take(dst),
    };
    e.int64(0);
    e.int32(
        i32::try_from(
            BATCH_HEADER_LEN
                .saturating_sub(12)
                .saturating_add(records.len()),
        )
        .unwrap_or(i32::MAX),
    );
    e.int32(-1);
    e.int8(2);
    e.int32(0);
    e.int16(codec.bits());
    e.int32(i32::try_from(recs.len().saturating_sub(1)).unwrap_or(i32::MAX));
    e.int64(first);
    e.int64(max_ts);
    e.int64(-1);
    e.int16(-1);
    e.int32(-1);
    e.int32(i32::try_from(recs.len()).unwrap_or(i32::MAX));
    e.b.extend_from_slice(&records);
    if let Some(batch) = e.b.get_mut(start..) {
        put_crc(batch);
    }
    *dst = e.b;
    Ok(())
}

/// Sets a batch's CRC, of its bytes from its attributes on.
fn put_crc(batch: &mut [u8]) {
    let crc = akio_crypto::crc::crc32c(batch.get(21..).unwrap_or_default());
    if let Some(c) = batch.get_mut(17..21) {
        c.copy_from_slice(&crc.to_be_bytes());
    }
}

fn be_u32(b: &[u8], at: usize) -> u32 {
    b.get(at..at.saturating_add(4))
        .and_then(|s| s.try_into().ok())
        .map_or(0, u32::from_be_bytes)
}

fn be_u64(b: &[u8], at: usize) -> u64 {
    b.get(at..at.saturating_add(8))
        .and_then(|s| s.try_into().ok())
        .map_or(0, u64::from_be_bytes)
}

/// An aborted transaction of a fetch's response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AbortedTxn {
    pub(crate) producer_id: i64,
    pub(crate) first_offset: i64,
}

/// Walks the record batches of a partition's record set as a fetch returns it: whole batches,
/// perhaps one cut short at the end, which is not an error. Control batches are skipped and,
/// read committed, the batches of aborted transactions.
#[derive(Debug, Default)]
pub(crate) struct BatchReader {
    pub(crate) max_batch_bytes: usize,
    /// Ascending by first offset; consumed from the front.
    pub(crate) aborted: Vec<AbortedTxn>,
    pub(crate) aborted_ids: HashSet<i64>,
}

impl BatchReader {
    /// Appends to `out` the records of `set` at or after `offset` and returns the offset past
    /// the last whole batch (or `offset` when there is none).
    pub(crate) fn read(
        &mut self,
        mut set: &[u8],
        offset: i64,
        out: &mut Vec<KRecord>,
    ) -> Result<i64, String> {
        let mut next = offset;
        let mut aborted = std::mem::take(&mut self.aborted).into_iter().peekable();
        let r = (|| {
            while set.len() >= 17 {
                #[allow(clippy::cast_possible_wrap)]
                let base_offset = be_u64(set, 0) as i64;
                #[allow(clippy::cast_possible_wrap)]
                let length = be_u32(set, 8) as i32;
                let Ok(length) = usize::try_from(length) else {
                    return Err(format!("kafka: record batch of {length} bytes"));
                };
                if length < BATCH_HEADER_LEN - 12 {
                    return Err(format!("kafka: record batch of {length} bytes"));
                }
                let total = length.saturating_add(12);
                if set.len() < total {
                    break; // cut short by the fetch's size
                }
                let (batch, rest) = set.split_at(total);
                set = rest;
                let magic = batch.get(16).copied().unwrap_or(0);
                if magic != 2 {
                    return Err(format!(
                        "kafka: record batch of magic {magic} (only 2 is read)"
                    ));
                }
                if akio_crypto::crc::crc32c(batch.get(21..).unwrap_or_default())
                    != be_u32(batch, 17)
                {
                    return Err(format!(
                        "kafka: record batch at offset {base_offset}: CRC mismatch"
                    ));
                }
                #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
                let attrs = (be_u32(batch, 21) >> 16) as i16;
                #[allow(clippy::cast_possible_wrap)]
                let last_offset = base_offset.saturating_add(i64::from(be_u32(batch, 23) as i32));
                #[allow(clippy::cast_possible_wrap)]
                let first_ts = be_u64(batch, 27) as i64;
                #[allow(clippy::cast_possible_wrap)]
                let max_ts = be_u64(batch, 35) as i64;
                #[allow(clippy::cast_possible_wrap)]
                let producer_id = be_u64(batch, 43) as i64;
                #[allow(clippy::cast_possible_wrap)]
                let count = be_u32(batch, 57) as i32;
                if last_offset < offset {
                    continue;
                }
                next = next.max(last_offset.saturating_add(1));
                // Read committed: a transaction begun at or before this batch's end is aborted
                // until its marker.
                while let Some(a) = aborted.next_if(|a| a.first_offset <= last_offset) {
                    self.aborted_ids.insert(a.producer_id);
                }
                let records = batch.get(BATCH_HEADER_LEN..).unwrap_or_default();
                if attrs & ATTR_CONTROL != 0 {
                    if !self.aborted_ids.is_empty() && is_abort_marker(records, attrs) {
                        self.aborted_ids.remove(&producer_id);
                    }
                    continue;
                }
                if attrs & ATTR_TRANSACTIONAL != 0 && self.aborted_ids.contains(&producer_id) {
                    continue;
                }
                let codec = Compression::of(attrs & ATTR_COMPRESSION).ok_or_else(|| {
                    format!("kafka: record batch at offset {base_offset}: an unknown codec")
                })?;
                let records = compress::decompress(codec, records, self.max_batch_bytes)
                    .map_err(|e| format!("kafka: record batch at offset {base_offset}: {e}"))?;
                let Ok(count) = usize::try_from(count) else {
                    return Err(format!(
                        "kafka: record batch at offset {base_offset}: {count} records in {} bytes",
                        records.len()
                    ));
                };
                if count > records.len() {
                    return Err(format!(
                        "kafka: record batch at offset {base_offset}: {count} records in {} bytes",
                        records.len()
                    ));
                }
                let mut d = Decoder::new(&records);
                for _ in 0..count {
                    let n = d.varint();
                    let Ok(n) = usize::try_from(n) else {
                        d.fail(SHORT);
                        break;
                    };
                    if n > d.remaining() {
                        d.fail(SHORT);
                        break;
                    }
                    let mut rd = Decoder::new(d.take(n));
                    rd.int8();
                    let ts_delta = rd.varint();
                    let off_delta = rd.varint();
                    let mut r = KRecord {
                        offset: base_offset.saturating_add(off_delta),
                        ..KRecord::default()
                    };
                    r.key = rd.varbytes().map(<[u8]>::to_vec);
                    r.value = rd.varbytes().map(<[u8]>::to_vec);
                    let nh = rd.varint();
                    if nh > 0 {
                        match usize::try_from(nh) {
                            Ok(nh) if nh <= rd.remaining() => {
                                r.headers.reserve(nh);
                                for _ in 0..nh {
                                    let k = rd.varbytes().unwrap_or_default();
                                    let v = rd.varbytes().map(<[u8]>::to_vec);
                                    r.headers.push(Header {
                                        key: String::from_utf8_lossy(k).into_owned(),
                                        value: v,
                                    });
                                }
                            }
                            _ => rd.fail(SHORT),
                        }
                    }
                    if let Some(e) = rd.err {
                        d.fail(e);
                        break;
                    }
                    r.timestamp = Some(if attrs & ATTR_LOG_APPEND_TIME != 0 {
                        max_ts
                    } else {
                        first_ts.saturating_add(ts_delta)
                    });
                    if r.offset >= offset {
                        out.push(r);
                    }
                }
                if let Some(e) = d.err {
                    return Err(format!("kafka: record batch at offset {base_offset}: {e}"));
                }
            }
            Ok(())
        })();
        self.aborted = aborted.collect();
        r.map(|()| next)
    }
}

/// Whether a control batch's one record is an abort marker: its key is a version and a type, 0
/// for an abort.
fn is_abort_marker(records: &[u8], attrs: i16) -> bool {
    if attrs & ATTR_COMPRESSION != 0 {
        return false; // control batches are not compressed
    }
    let mut d = Decoder::new(records);
    if d.varint() <= 0 {
        return false;
    }
    d.int8();
    d.varint();
    d.varint();
    let key = d.varbytes().unwrap_or_default();
    if d.err.is_some() || key.len() < 4 {
        return false;
    }
    key.get(2..4) == Some(&[0, 0][..])
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;

    fn rec(k: &str, v: Option<&str>, ts: i64) -> KRecord {
        KRecord {
            key: Some(k.as_bytes().to_vec()),
            value: v.map(|v| v.as_bytes().to_vec()),
            headers: vec![Header {
                key: "h".into(),
                value: Some(b"x".to_vec()),
            }],
            timestamp: Some(ts),
            offset: 0,
        }
    }

    /// Batches written and read back with each codec akit has; a cut batch at the end is not an
    /// error; a CRC flipped is.
    #[test]
    fn round_trip() {
        for codec in [Compression::None, Compression::Gzip, Compression::Zstd] {
            let recs = vec![
                rec("a", Some("1"), 1000),
                rec("b", None, 1005),
                rec("c", Some("3"), 999),
            ];
            let mut set = Vec::new();
            append_batch(&mut set, &recs, codec, 0).unwrap();
            // A second batch, its base offset set as a broker would.
            let at = set.len();
            append_batch(&mut set, &recs[..1], codec, 0).unwrap();
            set[at..at + 8].copy_from_slice(&3i64.to_be_bytes());
            put_crc(&mut set[at..]);
            let mut br = BatchReader {
                max_batch_bytes: 1 << 20,
                ..BatchReader::default()
            };
            let mut out = Vec::new();
            let next = br.read(&set, 0, &mut out).unwrap();
            assert_eq!(next, 4, "{codec}");
            assert_eq!(out.len(), 4);
            assert_eq!(out[1].value, None);
            assert_eq!(out[2].timestamp, Some(999));
            assert_eq!(out[3].offset, 3);
            assert_eq!(out[0].headers[0].key, "h");
            // From an offset inside the first batch.
            let mut out = Vec::new();
            br.read(&set, 2, &mut out).unwrap();
            assert_eq!(out.iter().map(|r| r.offset).collect::<Vec<_>>(), [2, 3]);
            // Cut short: the whole batches only.
            let mut out = Vec::new();
            assert_eq!(br.read(&set[..set.len() - 3], 0, &mut out).unwrap(), 3);
            // A CRC mismatch.
            let mut bad = set.clone();
            let last = bad.len() - 1;
            bad[last] ^= 1;
            assert!(
                br.read(&bad, 0, &mut Vec::new())
                    .unwrap_err()
                    .contains("CRC")
            );
        }
        assert!(append_batch(&mut Vec::new(), &[], Compression::None, 0).is_err());
    }
}
