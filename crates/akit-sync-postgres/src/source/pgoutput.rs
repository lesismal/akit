//! pgoutput's messages (protocols 1 and 2), as the stream's `XLogData` carry them, made into
//! records a transaction at a time (fit's `source_pgoutput.go`):
//! <https://www.postgresql.org/docs/current/protocol-logicalrep-message-formats.html>.
//!
//! A streamed transaction (protocol 2) is kept in a file of its own under the spool directory
//! until its stream commit, then read back as one transaction; a stream abort removes it, a
//! subtransaction's abort drops its changes by xid. A spool's file is removed when it is done
//! with, and when the decoder goes.

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use akit_sync::{Field, Op, Record, Stopped, Time, Tx, Value};

use super::lsn_position;
use super::values::decode_text;
use crate::wire::Lsn;

/// The most relations the decoder keeps: one a published table, described again after a change
/// of its schema.
const MAX_RELATIONS: usize = 100_000;
/// The most columns a relation has (PostgreSQL's own bound is 1,600).
const MAX_COLUMNS: usize = 1_664;
/// The most streamed transactions open at once, each a file.
const MAX_SPOOLS: usize = 1_024;
/// The most subtransactions of one streamed transaction aborted.
const MAX_ABORTED: usize = 1 << 20;
/// The largest message a spool takes, as the connection bounds them.
const MAX_SPOOLED: usize = 64 << 20;
/// A spool's buffer.
const SPOOL_BUF: usize = 64 << 10;

/// Why the decoder stopped: the pipeline's stop, or an error.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DecodeError {
    /// `emit` said the pipeline stops.
    Stopped,
    /// What was wrong.
    Bad(String),
}

impl From<Stopped> for DecodeError {
    fn from(_: Stopped) -> DecodeError {
        DecodeError::Stopped
    }
}

impl From<String> for DecodeError {
    fn from(e: String) -> DecodeError {
        DecodeError::Bad(e)
    }
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DecodeError::Stopped => Stopped.fmt(f),
            DecodeError::Bad(e) => f.write_str(e),
        }
    }
}

type Res<T> = Result<T, DecodeError>;

fn short() -> DecodeError {
    DecodeError::Bad("postgres: a pgoutput message cut short".into())
}

fn bad(t: u8) -> DecodeError {
    DecodeError::Bad(format!(
        "postgres: a malformed pgoutput message {:?}",
        char::from(t)
    ))
}

/// Reads a message's fields, big-endian; a short message sets `bad`.
struct Rd<'a> {
    b: &'a [u8],
    bad: bool,
}

impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        match (self.b.get(..n), self.b.get(n..)) {
            (Some(v), Some(rest)) if !self.bad => {
                self.b = rest;
                v
            }
            _ => {
                self.bad = true;
                &[]
            }
        }
    }

    fn arr<const N: usize>(&mut self) -> [u8; N] {
        self.take(N).try_into().unwrap_or([0; N])
    }

    fn u8(&mut self) -> u8 {
        self.arr::<1>()[0]
    }

    fn u16(&mut self) -> u16 {
        u16::from_be_bytes(self.arr())
    }

    fn u32(&mut self) -> u32 {
        u32::from_be_bytes(self.arr())
    }

    fn u64(&mut self) -> u64 {
        u64::from_be_bytes(self.arr())
    }

    fn cstr(&mut self) -> String {
        if let Some(i) = self.b.iter().position(|&c| c == 0) {
            let s = String::from_utf8_lossy(self.b.get(..i).unwrap_or_default()).into_owned();
            self.b = self.b.get(i.saturating_add(1)..).unwrap_or_default();
            return s;
        }
        self.bad = true;
        String::new()
    }

    /// A tuple's columns: their kind (`n` null, `u` an unchanged TOASTed value not sent, `t`
    /// text, `b` binary) and data.
    fn tuple(&mut self) -> Option<Vec<(u8, &'a [u8])>> {
        let n = usize::from(self.u16());
        if self.bad {
            return None;
        }
        let mut cols = Vec::with_capacity(n.min(self.b.len()));
        for _ in 0..n {
            let kind = self.u8();
            let data = if kind == b't' || kind == b'b' {
                let len = usize::try_from(self.u32()).unwrap_or(usize::MAX);
                self.take(len)
            } else {
                &[]
            };
            if self.bad {
                return None;
            }
            cols.push((kind, data));
        }
        Some(cols)
    }
}

/// A time of the protocol: microseconds since 2000-01-01.
pub(crate) fn pg_time(us: u64) -> Time {
    // fit's int64(us): the protocol's times are signed.
    let us = i64::from_ne_bytes(us.to_ne_bytes());
    let secs = us.div_euclid(1_000_000).saturating_add(946_684_800);
    let micros = u32::try_from(us.rem_euclid(1_000_000)).unwrap_or(0);
    Time::utc(secs, micros.saturating_mul(1000))
}

/// A column of a relation message.
#[derive(Debug, Clone)]
struct RelCol {
    name: String,
    oid: u32,
    /// The column is in the replica identity.
    ident: bool,
}

/// A table as a relation message describes it, with the columns its records' keys are made of.
#[derive(Debug, Clone)]
struct Relation {
    /// `schema.table`.
    ns: String,
    /// `d`, `n`, `f` or `i`.
    ident: u8,
    cols: Vec<RelCol>,
    key: Vec<usize>,
}

type Tuple<'a> = Vec<(u8, &'a [u8])>;

impl Relation {
    /// A tuple's row and key: a key tuple's row holds the identity's columns alone; an unchanged
    /// TOASTed value is taken from `old` when it has it, and left out otherwise.
    fn row(
        &self,
        tup: Option<&Tuple<'_>>,
        key_only: bool,
        old: Option<&Tuple<'_>>,
    ) -> Res<(Value, Value)> {
        let Some(tup) = tup else {
            return Ok((Value::Null, Value::Null));
        };
        let mut fields = Vec::with_capacity(tup.len());
        let mut vals: Vec<Option<Value>> = vec![None; tup.len()];
        for (i, &(kind, data)) in tup.iter().enumerate() {
            let Some(col) = self.cols.get(i) else {
                continue;
            };
            if key_only && !col.ident {
                continue;
            }
            let (kind, data) = match old.and_then(|o| o.get(i)) {
                Some(&(ok, od)) if kind == b'u' && ok != b'u' => (ok, od),
                _ => (kind, data),
            };
            let v = match kind {
                b'n' => Value::Null,
                b't' => decode_text(col.oid, &String::from_utf8_lossy(data)),
                b'u' => continue,
                k => {
                    return Err(DecodeError::Bad(format!(
                        "postgres: a column of {} in a format {:?} not asked for",
                        self.ns,
                        char::from(k)
                    )));
                }
            };
            if let Some(slot) = vals.get_mut(i) {
                *slot = Some(v.clone());
            }
            fields.push(Field::new(col.name.clone(), v));
        }
        if self.key.is_empty() {
            return Ok((Value::Map(fields), Value::Null));
        }
        let mut kf = Vec::with_capacity(self.key.len());
        for &i in &self.key {
            let (Some(Some(v)), Some(col)) = (vals.get(i), self.cols.get(i)) else {
                return Ok((Value::Map(fields), Value::Null));
            };
            kf.push(Field::new(col.name.clone(), v.clone()));
        }
        Ok((Value::Map(fields), Value::Map(kf)))
    }
}

/// What a spool's messages are read back by: each message, with the subtransactions aborted.
type SpoolFn<'f> = dyn FnMut(&[u8], &HashSet<u32>) -> Res<()> + 'f;

/// A streamed transaction's messages, kept in a file until its commit or abort, as the server
/// sends them before it knows which.
pub(crate) struct Spool {
    path: PathBuf,
    w: Option<BufWriter<File>>,
    aborted: HashSet<u32>,
}

impl std::fmt::Debug for Spool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Spool")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

fn spool_err(e: &dyn std::fmt::Display) -> DecodeError {
    DecodeError::Bad(format!("postgres: a streamed transaction's spool: {e}"))
}

impl Spool {
    fn new(dir: &Path, xid: u32) -> Res<Spool> {
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("akit-sync-pg-{xid}-{}-{n}", std::process::id()));
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| spool_err(&e))?;
        Ok(Spool {
            path,
            w: Some(BufWriter::with_capacity(SPOOL_BUF, f)),
            aborted: HashSet::new(),
        })
    }

    fn add(&mut self, msg: &[u8]) -> Res<()> {
        let w = self.w.as_mut().ok_or_else(|| spool_err(&"closed"))?;
        let n = u32::try_from(msg.len()).map_err(|_| spool_err(&"a message too large"))?;
        w.write_all(&n.to_be_bytes()).map_err(|e| spool_err(&e))?;
        w.write_all(msg).map_err(|e| spool_err(&e))
    }

    fn abort(&mut self, sub: u32) -> Res<()> {
        if self.aborted.len() >= MAX_ABORTED {
            return Err(spool_err(&format!(
                "more than {MAX_ABORTED} subtransactions aborted"
            )));
        }
        self.aborted.insert(sub);
        Ok(())
    }

    /// Reads the messages back, in order.
    fn each(&mut self, f: &mut SpoolFn<'_>) -> Res<()> {
        let w = self.w.take().ok_or_else(|| spool_err(&"closed"))?;
        let mut file = w.into_inner().map_err(|e| spool_err(&e.error()))?;
        file.seek(SeekFrom::Start(0)).map_err(|e| spool_err(&e))?;
        let mut r = BufReader::with_capacity(SPOOL_BUF, file);
        let mut buf = Vec::new();
        loop {
            let mut n = [0u8; 4];
            match read_full(&mut r, &mut n) {
                Ok(0) => return Ok(()),
                Ok(4) => {}
                Ok(_) => return Err(spool_err(&"cut short inside a length")),
                Err(e) => return Err(spool_err(&e)),
            }
            let size = usize::try_from(u32::from_be_bytes(n)).unwrap_or(usize::MAX);
            if size == 0 || size > MAX_SPOOLED {
                return Err(spool_err(&format!("a message of {size} bytes")));
            }
            buf.resize(size, 0);
            match read_full(&mut r, &mut buf) {
                Ok(k) if k == size => {}
                Ok(_) => return Err(spool_err(&"cut short")),
                Err(e) => return Err(spool_err(&e)),
            }
            f(&buf, &self.aborted)?;
        }
    }
}

/// Reads until `b` is full or the end: how much it read.
fn read_full(r: &mut impl Read, b: &mut [u8]) -> std::io::Result<usize> {
    let mut at = 0;
    while let Some(rest) = b.get_mut(at..).filter(|r| !r.is_empty()) {
        match r.read(rest) {
            Ok(0) => break,
            Ok(n) => at = at.saturating_add(n),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(at)
}

impl Drop for Spool {
    fn drop(&mut self) {
        drop(self.w.take());
        let _ = std::fs::remove_file(&self.path);
    }
}

/// The end of a transaction read: its end LSN, and whether it had records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Commit {
    pub(crate) end: Lsn,
    pub(crate) emitted: bool,
}

/// Where the decoder hands its records.
pub(crate) type Emit<'e> = dyn FnMut(Record) -> Result<(), Stopped> + 'e;

/// Turns pgoutput's messages into records, a transaction at a time: it holds back a
/// transaction's latest record until the next, or the commit, says whether it is the last.
pub(crate) struct Decoder {
    rels: HashMap<u32, Relation>,
    /// The primary keys' columns by namespace, from the catalog: a table of `REPLICA IDENTITY
    /// FULL` is keyed by them, not by every column.
    pk: HashMap<String, Vec<String>>,
    /// The checkpoint: a transaction committed before it was read.
    from: Lsn,

    // The transaction being read.
    pub(crate) in_tx: bool,
    skip: bool,
    xid: u32,
    final_lsn: Lsn,
    at: Time,
    n: u64,
    pending: Option<Record>,

    /// Streamed transactions, by xid, and the one a stream's segment is of.
    spools: HashMap<u32, Spool>,
    cur: Option<u32>,
    spool_dir: PathBuf,
}

impl std::fmt::Debug for Decoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Decoder")
            .field("relations", &self.rels.len())
            .field("in_tx", &self.in_tx)
            .field("spools", &self.spools.len())
            .finish_non_exhaustive()
    }
}

impl Decoder {
    pub(crate) fn new(pk: HashMap<String, Vec<String>>, from: Lsn, spool_dir: PathBuf) -> Decoder {
        Decoder {
            rels: HashMap::new(),
            pk,
            from,
            in_tx: false,
            skip: false,
            xid: 0,
            final_lsn: Lsn(0),
            at: Time::default(),
            n: 0,
            pending: None,
            spools: HashMap::new(),
            cur: None,
            spool_dir,
        }
    }

    /// Whether a streamed transaction is kept, not yet committed or aborted.
    pub(crate) fn spooling(&self) -> bool {
        !self.spools.is_empty()
    }

    /// Takes one `XLogData`'s message; the end of a transaction when it ends one.
    pub(crate) fn handle(&mut self, msg: &[u8], emit: &mut Emit<'_>) -> Res<Option<Commit>> {
        let (&t, body) = msg.split_first().ok_or_else(short)?;
        if let Some(xid) = self.cur {
            if !matches!(t, b'S' | b'E' | b'c' | b'A') {
                return match self.spools.get_mut(&xid) {
                    Some(sp) => sp.add(msg).map(|()| None),
                    None => Err(spool_err(&"gone")),
                };
            }
        }
        let mut r = Rd {
            b: body,
            bad: false,
        };
        match t {
            b'B' => {
                let (fin, ts, xid) = (Lsn(r.u64()), r.u64(), r.u32());
                if r.bad {
                    return Err(short());
                }
                self.begin(xid, fin, pg_time(ts));
                Ok(None)
            }
            b'C' => {
                r.u8();
                r.u64();
                let (end, ts) = (Lsn(r.u64()), r.u64());
                if r.bad {
                    return Err(short());
                }
                self.at = pg_time(ts);
                self.commit(end, emit).map(Some)
            }
            b'S' => {
                let xid = r.u32();
                r.u8();
                if r.bad {
                    return Err(short());
                }
                if !self.spools.contains_key(&xid) {
                    if self.spools.len() >= MAX_SPOOLS {
                        return Err(spool_err(&format!(
                            "more than {MAX_SPOOLS} streamed transactions open"
                        )));
                    }
                    let sp = Spool::new(&self.spool_dir, xid)?;
                    self.spools.insert(xid, sp);
                }
                self.cur = Some(xid);
                Ok(None)
            }
            b'E' => {
                self.cur = None;
                Ok(None)
            }
            b'c' => {
                let xid = r.u32();
                r.u8();
                let (commit, end, ts) = (Lsn(r.u64()), Lsn(r.u64()), r.u64());
                if r.bad {
                    return Err(short());
                }
                self.stream_commit(xid, commit, end, pg_time(ts), emit)
                    .map(Some)
            }
            b'A' => {
                let (xid, sub) = (r.u32(), r.u32());
                if r.bad {
                    return Err(short());
                }
                if sub == xid {
                    self.spools.remove(&xid);
                } else if let Some(sp) = self.spools.get_mut(&xid) {
                    sp.abort(sub)?;
                }
                Ok(None)
            }
            _ => self.change(t, &mut r, None, emit).map(|()| None),
        }
    }

    fn begin(&mut self, xid: u32, fin: Lsn, at: Time) {
        self.in_tx = true;
        self.xid = xid;
        self.final_lsn = fin;
        self.at = at;
        self.n = 0;
        self.pending = None;
        // A transaction committed before the checkpoint was read; the server starts at the
        // slot's confirmed position, which may be earlier.
        self.skip = fin < self.from;
    }

    /// Ends the transaction: its last record goes with the position.
    fn commit(&mut self, end: Lsn, emit: &mut Emit<'_>) -> Res<Commit> {
        self.in_tx = false;
        let p = self.pending.take();
        let emitted = p.is_some();
        if let Some(mut p) = p {
            p.tx.last = true;
            p.position = Some(lsn_position(end));
            emit(p)?;
        }
        Ok(Commit { end, emitted })
    }

    /// A relation, type, origin, insert, update, delete, truncate or logical message; streamed
    /// ones begin with their (sub)transaction's xid, which `aborted` says to drop.
    fn change(
        &mut self,
        t: u8,
        r: &mut Rd<'_>,
        aborted: Option<&HashSet<u32>>,
        emit: &mut Emit<'_>,
    ) -> Res<()> {
        match t {
            b'O' => return Ok(()),
            b'R' | b'Y' | b'I' | b'U' | b'D' | b'T' | b'M' => {}
            _ => {
                return Err(DecodeError::Bad(format!(
                    "postgres: an unknown pgoutput message {:?}",
                    char::from(t)
                )));
            }
        }
        if let Some(aborted) = aborted {
            if aborted.contains(&r.u32()) {
                return Ok(());
            }
        }
        match t {
            b'R' => return self.relation(r),
            // A type's name; a logical message (not asked for).
            b'Y' | b'M' => return Ok(()),
            b'T' => {
                let n = usize::try_from(r.u32()).unwrap_or(usize::MAX);
                let opts = r.u8();
                if r.bad || n > r.b.len() / 4 {
                    return Err(short());
                }
                for _ in 0..n {
                    let rel = self.rel(r.u32())?;
                    let mut stmt = format!("TRUNCATE {}", rel.ns);
                    if opts & 2 != 0 {
                        stmt.push_str(" RESTART IDENTITY");
                    }
                    if opts & 1 != 0 {
                        stmt.push_str(" CASCADE");
                    }
                    let mut rec = Record::default();
                    rec.namespace.clone_from(&rel.ns);
                    rec.op = Some(Op::Ddl);
                    rec.after = Value::Map(vec![
                        Field::new("statement", Value::String(stmt)),
                        Field::new("truncate", Value::Bool(true)),
                    ]);
                    self.add(rec, emit)?;
                }
                return Ok(());
            }
            _ => {}
        }
        let rel = self.rel(r.u32())?.clone();
        let (mut old, mut new, mut old_kind) = (None, None, 0u8);
        match t {
            b'I' => {
                if r.u8() != b'N' {
                    return Err(bad(t));
                }
                new = r.tuple();
            }
            b'U' => {
                let mut k = r.u8();
                if k == b'K' || k == b'O' {
                    old_kind = k;
                    old = r.tuple();
                    k = r.u8();
                }
                if k != b'N' {
                    return Err(bad(t));
                }
                new = r.tuple();
            }
            _ => {
                old_kind = r.u8();
                if old_kind != b'K' && old_kind != b'O' {
                    return Err(bad(t));
                }
                old = r.tuple();
            }
        }
        let width =
            |tup: &Option<Tuple<'_>>| tup.as_ref().is_some_and(|c| c.len() != rel.cols.len());
        let missing = match t {
            b'I' => new.is_none(),
            b'D' => old.is_none(),
            _ => new.is_none() || (old_kind != 0 && old.is_none()),
        };
        if r.bad || missing || width(&new) || width(&old) {
            return Err(bad(t));
        }
        let (before, before_key) = rel.row(old.as_ref(), old_kind == b'K', None)?;
        let full = if old_kind == b'O' { old.as_ref() } else { None };
        let (after, after_key) = rel.row(new.as_ref(), false, full)?;
        let rec = |op: Op, key: Value, before: Value, after: Value| {
            let mut r = Record::default();
            r.namespace.clone_from(&rel.ns);
            r.op = Some(op);
            r.key = key;
            r.before = before;
            r.after = after;
            r
        };
        match t {
            b'I' => self.add(rec(Op::Insert, after_key, Value::Null, after), emit),
            b'D' => self.add(rec(Op::Delete, before_key, before, Value::Null), emit),
            _ if old.is_some() && !before_key.is_null() && before_key != after_key => {
                // The key changed: the old row goes, the new one comes, so that a sink writing
                // by key does not keep both.
                self.add(rec(Op::Delete, before_key, before, Value::Null), emit)?;
                self.add(rec(Op::Insert, after_key, Value::Null, after), emit)
            }
            _ => self.add(rec(Op::Update, after_key, before, after), emit),
        }
    }

    fn rel(&self, oid: u32) -> Res<&Relation> {
        self.rels.get(&oid).ok_or_else(|| {
            DecodeError::Bad(format!(
                "postgres: a change of relation {oid} before its relation message"
            ))
        })
    }

    /// Reads a relation message.
    fn relation(&mut self, r: &mut Rd<'_>) -> Res<()> {
        let oid = r.u32();
        let (schema, name) = (r.cstr(), r.cstr());
        let ident = r.u8();
        let n = usize::from(r.u16());
        if r.bad || n > r.b.len() || n > MAX_COLUMNS {
            return Err(short());
        }
        let mut cols = Vec::with_capacity(n);
        for _ in 0..n {
            let flags = r.u8();
            let name = r.cstr();
            let oid = r.u32();
            r.u32(); // the type modifier
            cols.push(RelCol {
                name,
                oid,
                ident: flags & 1 != 0,
            });
        }
        if r.bad {
            return Err(short());
        }
        let mut rel = Relation {
            ns: format!("{schema}.{name}"),
            ident,
            cols,
            key: Vec::new(),
        };
        // The primary key keys a table, or, without one, or with REPLICA IDENTITY USING
        // INDEX, the replica identity's columns.
        if let Some(pk) = self.pk.get(&rel.ns).filter(|pk| !pk.is_empty()) {
            if rel.ident != b'i' {
                for name in pk {
                    for (i, c) in rel.cols.iter().enumerate() {
                        if &c.name == name {
                            rel.key.push(i);
                        }
                    }
                }
                if rel.key.len() != pk.len() {
                    rel.key.clear();
                }
            }
        }
        if rel.key.is_empty() {
            rel.key = rel
                .cols
                .iter()
                .enumerate()
                .filter(|(_, c)| c.ident)
                .map(|(i, _)| i)
                .collect();
        }
        if !self.rels.contains_key(&oid) && self.rels.len() >= MAX_RELATIONS {
            return Err(DecodeError::Bad(format!(
                "postgres: more than {MAX_RELATIONS} relations"
            )));
        }
        self.rels.insert(oid, rel);
        Ok(())
    }

    /// Hands on the transaction's previous record and holds `r` back.
    fn add(&mut self, mut r: Record, emit: &mut Emit<'_>) -> Res<()> {
        if !self.in_tx {
            return Err(DecodeError::Bad(
                "postgres: a change outside a transaction".into(),
            ));
        }
        if self.skip {
            return Ok(());
        }
        "postgres".clone_into(&mut r.source);
        r.commit_time = Some(self.at);
        r.tx = Tx {
            id: self.xid.to_string(),
            first: self.n == 0,
            last: false,
        };
        self.n = self.n.saturating_add(1);
        if let Some(p) = self.pending.replace(r) {
            emit(p)?;
        }
        Ok(())
    }

    /// Reads a streamed transaction from its spool, as one transaction.
    fn stream_commit(
        &mut self,
        xid: u32,
        commit: Lsn,
        end: Lsn,
        at: Time,
        emit: &mut Emit<'_>,
    ) -> Res<Commit> {
        let sp = self.spools.remove(&xid);
        if self.cur == Some(xid) {
            self.cur = None;
        }
        self.begin(xid, commit, at);
        if let Some(mut sp) = sp {
            sp.each(&mut |msg, aborted| {
                let (&t, body) = msg.split_first().ok_or_else(short)?;
                let mut r = Rd {
                    b: body,
                    bad: false,
                };
                self.change(t, &mut r, Some(aborted), emit)
            })?;
        }
        self.commit(end, emit)
    }
}

#[cfg(test)]
impl Decoder {
    /// The spool of `xid`'s file, for the tests that break it.
    pub(crate) fn spool_path(&self, xid: u32) -> Option<PathBuf> {
        self.spools.get(&xid).map(|s| s.path.clone())
    }

    /// Writes out what `xid`'s spool buffers.
    pub(crate) fn spool_flush(&mut self, xid: u32) {
        if let Some(w) = self.spools.get_mut(&xid).and_then(|s| s.w.as_mut()) {
            let _ = w.flush();
        }
    }

    /// Closes `xid`'s spool's file under it.
    pub(crate) fn spool_close(&mut self, xid: u32) {
        if let Some(s) = self.spools.get_mut(&xid) {
            s.w = None;
        }
    }
}
