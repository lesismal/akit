//! Records' IDs for sinks whose servers drop a message sent twice by its ID (fit's `recordid.go`).

use std::fmt::Write as _;

use akio_crypto::hash::Sha256;

use crate::record::Record;

/// A record's own coordinate in its source, which does not change however the source's reads of
/// its partitions or streams interleave (fit's `Origin`): a Kafka topic, partition, offset and the
/// record's place among the message's records; a Pulsar partition and message ID; a stream
/// queue's offset. `stream` and `n` mean what the source says; only their equality counts. A
/// record has an origin when `stream` is not empty.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Origin {
    /// What `n` counts in: a topic, a stream, a transaction.
    pub stream: String,
    /// The numbers that place the record in `stream`.
    pub n: [u64; 4],
}

impl Origin {
    /// Whether the record has an origin.
    #[must_use]
    pub fn is_set(&self) -> bool {
        !self.stream.is_empty()
    }
}

fn uvarint(dst: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        dst.push(u8::try_from(v & 0x7f).unwrap_or(0) | 0x80);
        v >>= 7;
    }
    dst.push(u8::try_from(v).unwrap_or(0));
}

impl AsRef<Record> for Record {
    fn as_ref(&self) -> &Record {
        self
    }
}

impl Record {
    /// Appends to `dst` the bytes that name the record by its origin, which [`record_ids`]
    /// hashes: the pipeline's name, its source, its origin and its place among the records the
    /// transforms made of its source record (fit's `AppendOrigin`). Nothing when the record has
    /// no origin. Sinks that name a request, a load or an object by its records use it in place
    /// of their positions.
    pub fn append_origin(&self, dst: &mut Vec<u8>) {
        if !self.origin.is_set() {
            return;
        }
        let pipeline = self.pipeline().unwrap_or_default();
        for s in [pipeline, self.source.as_str(), self.origin.stream.as_str()] {
            uvarint(dst, u64::try_from(s.len()).unwrap_or(u64::MAX));
            dst.extend_from_slice(s.as_bytes());
        }
        for n in self.origin.n {
            dst.extend_from_slice(&n.to_be_bytes());
        }
        dst.extend_from_slice(&self.sub.to_be_bytes());
    }
}

/// The first 16 bytes of `sum`, in hex.
fn hex16(sum: &[u8]) -> String {
    let mut s = String::with_capacity(32);
    for b in sum.iter().take(16) {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// The ID of a record with an origin; the leading `o` keeps it apart from a position's.
fn origin_id(r: &Record) -> String {
    let mut b = Vec::with_capacity(128);
    b.push(b'o');
    r.append_origin(&mut b);
    hex16(Sha256::digest(&b).as_ref())
}

fn position_id(pos: &[u8], sign: &str, n: usize) -> String {
    let mut b = Vec::with_capacity(pos.len().saturating_add(24));
    b.extend_from_slice(pos);
    b.extend_from_slice(sign.as_bytes());
    b.extend_from_slice(n.to_string().as_bytes());
    hex16(Sha256::digest(&b).as_ref())
}

/// An ID for each record of `batch`, the same each time the records are written again, for
/// sinks whose servers drop a message sent twice by its ID (a NATS JetStream message ID, a
/// message property): 32 hex digits of a SHA-256 (fit's `RecordIDs`).
///
/// A record with an [`Origin`] is named by it: the pipeline it goes through, its source, its
/// origin and its place among the records the transforms made of its source record, which a
/// replay after a restart repeats however the source's partitions interleave and however batches
/// are cut, and which two pipelines of equal origins do not share.
///
/// A record without one is named by a position and a distance: by the anchor at or after it in
/// the batch, the last of a run of records with one position (a transform's records share their
/// source record's), and how many records before the anchor it is; a record with none at or
/// after it, by the nearest record before it with a position and how far past it it is. A batch
/// with no position at all gets IDs of its records' canonical JSON and their place, which only a
/// batch written again whole repeats.
#[must_use]
pub fn record_ids<R: AsRef<Record>>(batch: &[R]) -> Vec<String> {
    let mut ids = vec![String::new(); batch.len()];
    let mut anchor: Option<usize> = None;
    for (i, r) in batch.iter().enumerate().rev() {
        let r = r.as_ref();
        if let Some(p) = &r.position {
            let next = batch.get(i.saturating_add(1)).map(|n| &n.as_ref().position);
            if next.is_none_or(|n| n.as_deref() != Some(p.as_str())) {
                anchor = Some(i);
            }
        }
        if let Some(id) = ids.get_mut(i) {
            if r.origin.is_set() {
                *id = origin_id(r);
            } else if let Some(a) = anchor {
                let pos = batch
                    .get(a)
                    .and_then(|x| x.as_ref().position.as_deref())
                    .unwrap_or_default();
                *id = position_id(pos.as_bytes(), "-", a.saturating_sub(i));
            }
        }
    }
    let mut last: Option<usize> = None;
    for (i, r) in batch.iter().enumerate() {
        let r = r.as_ref();
        if r.position.is_some() {
            last = Some(i);
        }
        let Some(id) = ids.get_mut(i) else {
            continue;
        };
        if !id.is_empty() {
            continue;
        }
        *id = match last {
            Some(l) => {
                let pos = batch
                    .get(l)
                    .and_then(|x| x.as_ref().position.as_deref())
                    .unwrap_or_default();
                position_id(pos.as_bytes(), "+", i.saturating_sub(l))
            }
            None => {
                let mut b = String::new();
                let _ = r.append_json(&mut b);
                position_id(b.as_bytes(), "#", i)
            }
        };
    }
    ids
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::indexing_slicing,
        clippy::field_reassign_with_default,
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation
    )]
    use std::collections::{HashMap, HashSet};
    use std::sync::Arc;

    use super::*;
    use crate::record::{Op, Tx};
    use crate::value::{Field, Value};

    fn rec(op: Op, tx: Tx, pos: Option<&str>) -> Record {
        let mut r = Record::default();
        r.op = Some(op);
        r.tx = tx;
        r.position = pos.map(str::to_owned);
        r
    }

    /// fit's `TestRecordIDs`.
    #[test]
    fn positions() {
        let tx = |first, last, id: &str| Tx {
            id: id.to_owned(),
            first,
            last,
        };
        let a = rec(Op::Insert, tx(true, false, "t"), None);
        let b = rec(Op::Insert, tx(false, true, "t"), Some(r#"{"n":2}"#));
        let c = rec(Op::Insert, Tx::default(), Some(r#"{"n":3}"#));
        let c2 = rec(Op::Update, Tx::default(), Some(r#"{"n":3}"#));
        let d = rec(Op::Insert, tx(true, false, "u"), None);
        let whole = record_ids(&[a.clone(), b.clone(), c.clone(), c2.clone(), d.clone()]);
        let mut seen = HashSet::new();
        for id in &whole {
            assert!(id.len() == 32 && seen.insert(id.clone()), "{whole:?}");
        }
        let tail = record_ids(&[c.clone(), c2.clone(), d.clone()]);
        assert_eq!(tail[..], whole[2..], "cut at a checkpoint");
        assert_eq!(record_ids(&[a.clone(), b.clone()])[..], whole[..2]);
        let x = record_ids(&[a.clone(), d.clone()]);
        let y = record_ids(&[a, d]);
        assert!(x == y && x[0] != x[1], "no positions: {x:?} {y:?}");
        assert!(record_ids::<Record>(&[]).is_empty());
    }

    struct Partitioned {
        source: &'static str,
        origin: fn(usize, usize) -> Origin,
        order: Vec<usize>,
        next: HashMap<usize, usize>,
    }

    impl Partitioned {
        fn read(&mut self, p: usize) -> Record {
            let m = match self.next.get(&p) {
                Some(&m) => m,
                None => {
                    self.order.push(p);
                    0
                }
            };
            self.next.insert(p, m + 1);
            let pos = self
                .order
                .iter()
                .map(|q| format!("\"{q}\":{}", self.next[q]))
                .collect::<Vec<_>>()
                .join(",");
            let mut r = Record::default();
            r.source = self.source.to_owned();
            r.op = Some(Op::Message);
            r.origin = (self.origin)(p, m);
            r.position = Some(format!("{{{pos}}}"));
            r.after = Value::Map(vec![
                Field::new("p", Value::Int(i64::try_from(p).unwrap())),
                Field::new("m", Value::Int(i64::try_from(m).unwrap())),
            ]);
            r
        }
    }

    /// fit's `replayIDs`: a restart reading the partitions in another order, its batches cut
    /// otherwise, gives each record the ID it had.
    fn replay(source: &'static str, origin: fn(usize, usize) -> Origin) {
        let first = [0, 1, 0, 2, 1, 1, 0, 2, 2, 0, 1, 2];
        let mut run1 = Partitioned {
            source,
            origin,
            order: Vec::new(),
            next: HashMap::new(),
        };
        let recs: Vec<Record> = first.iter().map(|&p| run1.read(p)).collect();
        let ids: HashMap<String, String> = record_ids(&recs)
            .into_iter()
            .enumerate()
            .map(|(i, id)| (format!("{:?}", recs[i].after), id))
            .collect();
        const K: usize = 4;
        // The checkpoint after the fourth record: each partition's next, `{"0":2,"1":1}`.
        let at: HashMap<usize, usize> = recs[K - 1]
            .position
            .as_deref()
            .unwrap()
            .trim_matches(|c| c == '{' || c == '}')
            .split(',')
            .map(|kv| {
                let (k, v) = kv.split_once(':').unwrap();
                (k.trim_matches('"').parse().unwrap(), v.parse().unwrap())
            })
            .collect();
        let mut run2 = Partitioned {
            source,
            origin,
            order: Vec::new(),
            next: HashMap::new(),
        };
        for p in [2usize, 1, 0] {
            run2.order.push(p);
            run2.next.insert(p, at[&p]);
        }
        let mut left: HashMap<usize, usize> = HashMap::new();
        for &p in &first[K..] {
            *left.entry(p).or_default() += 1;
        }
        let mut again = Vec::new();
        for p in [2usize, 2, 1, 2, 1, 0, 1, 0, 1, 2, 0] {
            if let Some(l) = left.get_mut(&p).filter(|l| **l > 0) {
                *l -= 1;
                again.push(run2.read(p));
            }
        }
        assert_eq!(again.len(), first.len() - K);
        for cut in [&again[..], &again[..3], &again[3..]] {
            for (i, id) in record_ids(cut).iter().enumerate() {
                let key = format!("{:?}", cut[i].after);
                assert_eq!(ids.get(&key), Some(id), "{source}: {key} replayed");
            }
        }
        // Without the origin, the positions alone give other IDs: the gap the origin closes.
        let strip = |rs: &[Record]| -> Vec<Record> {
            rs.iter()
                .map(|r| {
                    let mut c = r.clone();
                    c.origin = Origin::default();
                    c
                })
                .collect()
        };
        let before = record_ids(&strip(&recs));
        let after = record_ids(&strip(&again));
        let same = after.iter().filter(|id| before.contains(id)).count();
        assert!(
            same < after.len(),
            "{source}: positions alone kept every ID"
        );
    }

    #[test]
    fn replay_kafka() {
        replay("kafka", |p, m| Origin {
            stream: "orders".to_owned(),
            n: [p as u64, 100 + m as u64, 0, 0],
        });
    }

    #[test]
    fn replay_pulsar() {
        replay("pulsar", |p, m| Origin {
            stream: format!("persistent://public/default/orders-partition-{p}"),
            n: [7 + p as u64, (m / 2) as u64, (m % 2) as u64, 0],
        });
    }

    /// fit's `TestRecordIDsOrigin`.
    #[test]
    fn origins() {
        let o = Origin {
            stream: "s".to_owned(),
            n: [1, 2, 0, 0],
        };
        let mut r = Record::default();
        r.source = "kafka".to_owned();
        r.origin = o.clone();
        r.position = Some(r#"{"a":1}"#.to_owned());
        let mut same = r.clone();
        same.position = Some(r#"{"b":2}"#.to_owned());
        let mut other = Record::default();
        other.source = "pulsar".to_owned();
        other.origin = o;
        let mut sub = r.clone();
        sub.sub = 1;
        let mut plain = Record::default();
        plain.op = Some(Op::Insert);
        let got = record_ids(&[r.clone(), sub.clone(), other, plain.clone()]);
        assert_eq!(record_ids(&[same.clone()])[0], got[0], "another position");
        assert!(
            got[0] != got[1] && got[0] != got[2] && got[1] != got[2],
            "{got:?}"
        );
        assert_eq!(
            got[3],
            position_id(sub.position.as_deref().unwrap().as_bytes(), "+", 2)
        );
        let mut b = b"x".to_vec();
        plain.append_origin(&mut b);
        assert_eq!(b, b"x");
        let mut b = Vec::new();
        r.append_origin(&mut b);
        assert!(!b.is_empty());
        // Another pipeline's record of the same origin has an ID of its own.
        let mut piped = same;
        piped.pipeline = Some(Arc::from("other"));
        assert_ne!(record_ids(&[piped])[0], got[0]);
    }
}
