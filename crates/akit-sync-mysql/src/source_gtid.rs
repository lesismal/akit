//! The source's GTID positions (fit's `source_gtid.go`): MySQL's GTID sets, tagged GTIDs
//! included, and MariaDB's GTID positions, as the servers write them and as the dump commands
//! send them.

use std::collections::BTreeMap;
use std::fmt;

/// A MySQL GTID set: by source, a UUID and, for MySQL 8.3's tagged GTIDs, `:tag`, the intervals
/// of transaction numbers, sorted and apart, each `[start, end)`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct GtidSet(BTreeMap<String, Vec<(i64, i64)>>);

/// `u`'s 16 bytes, when it is a UUID as MySQL writes one: 36 characters, 32 hex digits and four
/// dashes.
fn uuid_bytes(u: &str) -> Option<[u8; 16]> {
    if u.len() != 36 {
        return None;
    }
    let hex: Vec<u8> = u.bytes().filter(|c| *c != b'-').collect();
    if hex.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (o, pair) in out.iter_mut().zip(hex.chunks(2)) {
        let s = std::str::from_utf8(pair).ok()?;
        *o = u8::from_str_radix(s, 16).ok()?;
    }
    Some(out)
}

/// Whether `f` is a GTID's tag: a letter or `_`, then letters, digits or `_`, 32 at most.
fn valid_tag(f: &str) -> bool {
    if f.is_empty() || f.len() > 32 {
        return false;
    }
    f.bytes().enumerate().all(|(i, c)| {
        let c = c.to_ascii_lowercase();
        c.is_ascii_lowercase() || c == b'_' || i > 0 && c.is_ascii_digit()
    })
}

impl GtidSet {
    /// Reads a set as MySQL writes it: `uuid:1-5:7,uuid:tag:1-3`, whitespace (MySQL breaks lines
    /// after the commas) ignored. A tag applies to the intervals after it.
    pub(crate) fn parse(s: &str) -> Result<GtidSet, String> {
        let mut g = GtidSet::default();
        let s: String = s
            .chars()
            .filter(|c| !matches!(c, ' ' | '\n' | '\r' | '\t'))
            .collect();
        if s.is_empty() {
            return Ok(g);
        }
        for part in s.split(',') {
            let mut fields = part.split(':');
            let first = fields.next().unwrap_or_default();
            let uuid = first.to_ascii_lowercase();
            if uuid_bytes(&uuid).is_none() {
                return Err(format!(
                    "mysql: {s:?} is not a GTID set: {first:?} is not a UUID"
                ));
            }
            let mut sid = uuid.clone();
            for f in fields {
                if !f.bytes().next().is_some_and(|c| c.is_ascii_digit()) {
                    if !valid_tag(f) {
                        return Err(format!("mysql: {s:?} is not a GTID set: a tag {f:?}"));
                    }
                    sid = format!("{uuid}:{}", f.to_ascii_lowercase());
                    continue;
                }
                let bad = || format!("mysql: {s:?} is not a GTID set: an interval {f:?}");
                let (lo, hi) = match f.split_once('-') {
                    Some((lo, hi)) => (lo, Some(hi)),
                    None => (f, None),
                };
                let a: i64 = lo.parse().map_err(|_| bad())?;
                let b: i64 = match hi {
                    Some(h) => h.parse().map_err(|_| bad())?,
                    None => a,
                };
                if a < 1 || b < a || b == i64::MAX {
                    return Err(bad());
                }
                g.add_range(&sid, a, b.saturating_add(1));
            }
        }
        Ok(g)
    }

    /// Adds transaction `gno` of source `sid`.
    pub(crate) fn add(&mut self, sid: &str, gno: i64) {
        self.add_range(sid, gno, gno.saturating_add(1));
    }

    /// Adds `[a, b)` to `sid`'s intervals, merging those it touches.
    fn add_range(&mut self, sid: &str, a: i64, b: i64) {
        let iv = self.0.entry(sid.to_owned()).or_default();
        let i = iv.iter().position(|x| x.1 >= a).unwrap_or(iv.len());
        let (mut a, mut b) = (a, b);
        let mut j = i;
        while let Some(x) = iv.get(j) {
            if x.0 > b {
                break;
            }
            a = a.min(x.0);
            b = b.max(x.1);
            j = j.saturating_add(1);
        }
        iv.splice(i..j, [(a, b)]);
    }

    /// The sources with intervals, sorted.
    fn sids(&self) -> impl Iterator<Item = (&String, &Vec<(i64, i64)>)> {
        self.0.iter().filter(|(_, iv)| !iv.is_empty())
    }

    /// Whether the set holds tagged GTIDs.
    pub(crate) fn tagged(&self) -> bool {
        self.0.keys().any(|k| k.contains(':'))
    }

    /// The set as `COM_BINLOG_DUMP_GTID` sends it, for a set without tags: the count of sources,
    /// then each one's UUID, count of intervals and intervals.
    pub(crate) fn encode(&self) -> Vec<u8> {
        let sids: Vec<_> = self.sids().collect();
        let mut b = Vec::new();
        b.extend_from_slice(&u64::try_from(sids.len()).unwrap_or(0).to_le_bytes());
        for (sid, iv) in sids {
            b.extend_from_slice(&uuid_bytes(sid).unwrap_or_default());
            b.extend_from_slice(&u64::try_from(iv.len()).unwrap_or(0).to_le_bytes());
            for (s, e) in iv {
                b.extend_from_slice(&s.to_le_bytes());
                b.extend_from_slice(&e.to_le_bytes());
            }
        }
        b
    }
}

impl fmt::Display for GtidSet {
    /// The set as MySQL reads it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (n, (sid, iv)) in self.sids().enumerate() {
            if n > 0 {
                f.write_str(",")?;
            }
            f.write_str(sid)?;
            for (s, e) in iv {
                write!(f, ":{s}")?;
                if *e > s.saturating_add(1) {
                    write!(f, "-{}", e.saturating_sub(1))?;
                }
            }
        }
        Ok(())
    }
}

/// A MariaDB GTID position: the last GTID of each replication domain, `domain-server-sequence`,
/// as `gtid_binlog_pos` has it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct MariaPos(BTreeMap<u32, String>);

impl MariaPos {
    pub(crate) fn parse(s: &str) -> Result<MariaPos, String> {
        let mut p = MariaPos::default();
        for part in s.trim().split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let f: Vec<&str> = part.split('-').collect();
            let n: Vec<Option<u64>> = f.iter().map(|x| x.parse().ok()).collect();
            let (Some(Some(domain)), Some(Some(server)), Some(Some(_)), 3) =
                (n.first(), n.get(1), n.get(2), n.len())
            else {
                return Err(format!("mysql: {s:?} is not a MariaDB GTID position"));
            };
            let (Ok(domain), Ok(_)) = (u32::try_from(*domain), u32::try_from(*server)) else {
                return Err(format!("mysql: {s:?} is not a MariaDB GTID position"));
            };
            p.0.insert(domain, part.to_owned());
        }
        Ok(p)
    }

    /// Sets domain `d`'s last GTID.
    pub(crate) fn set(&mut self, d: u32, gtid: String) {
        self.0.insert(d, gtid);
    }
}

impl fmt::Display for MariaPos {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (n, g) in self.0.values().enumerate() {
            if n > 0 {
                f.write_str(",")?;
            }
            f.write_str(g)?;
        }
        Ok(())
    }
}
