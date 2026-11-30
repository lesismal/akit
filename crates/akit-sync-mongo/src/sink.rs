//! The sink `mongo` (fit's `sync/mongo/sink.go`, I190): records written as unordered bulk writes
//! to a replica set's primary, a standalone server or a mongos. Inserts, updates and messages are
//! upserts replacing the document whose `_id` the record's key makes with the row; deletes are
//! deletes by that `_id`; DDL is acknowledged, not written. A replay converges.
//!
//! Within a batch each document's last record is sent, the upserts and the deletes of each
//! collection in one `update` and one `delete` (`ordered: false`), cut by `max_request_bytes`
//! and 100,000 statements. When a document fails, the batch is written again from that
//! document's first record, in runs of distinct documents in order, so that the error names the
//! exact record and everything before it is written. A document's write error is permanent
//! unless its code may pass (a write conflict, a stepdown, an interruption, a lock or a time
//! limit); a command's error is retried unless its code says the command cannot pass as it is; a
//! `writeConcernError` is retried. No transactions.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use akit_config::sync::MongoSink as Conf;
use akit_sync::{Ctx, Field, Op, Record, Registry, Sink, Value, WriteError};

use crate::conn::new_client;
use crate::wire::{Bson, Client, D, Error, Raw, Sequence, TYPE_DOCUMENT, marshal, marshal_value};

/// The largest document MongoDB stores.
pub const MAX_DOCUMENT_BYTES: usize = 16 << 20;

/// The most statements of one `update` or `delete`, MongoDB's `maxWriteBatchSize`.
pub const MAX_WRITE_OPS: usize = 100_000;

/// The codes of a document's write errors that may pass: the primary stepping down, a write
/// conflict, a lock or a time limit, an interruption.
const TRANSIENT_WRITE_CODES: [i64; 19] = [
    6, 7, 24, 46, 50, 64, 89, 91, 112, 133, 189, 262, 9001, 10058, 10107, 11600, 11602, 13435,
    13436,
];

/// The codes of a command's errors that cannot pass, the collection's or the statements' fault;
/// any other (authentication, a primary lost, a time limit) is retried.
const PERMANENT_COMMAND_CODES: [i32; 6] = [2, 9, 14, 72, 73, 10334];

/// The sink `mongo`.
pub struct MongoSink {
    client: Client,
    database: String,
    collection: String,
    /// The write concern sent with each command; none when empty.
    wc: D,
    max_bytes: usize,
    /// [`MAX_DOCUMENT_BYTES`]; smaller in tests.
    pub(crate) max_doc_bytes: usize,
    /// [`MAX_WRITE_OPS`]; smaller in tests.
    pub(crate) max_ops: usize,
}

impl fmt::Debug for MongoSink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MongoSink")
            .field("database", &self.database)
            .field("collection", &self.collection)
            .field("wc", &self.wc)
            .field("max_bytes", &self.max_bytes)
            .finish_non_exhaustive()
    }
}

impl Drop for MongoSink {
    fn drop(&mut self) {
        self.client.close();
    }
}

/// Why a statement failed: the message, and whether trying again cannot cure it.
#[derive(Debug, Clone)]
struct Fail {
    msg: String,
    permanent: bool,
}

/// A record as the sink writes it: an update or delete statement of a collection.
struct Stmt {
    /// The record's index in the batch.
    idx: usize,
    db: String,
    coll: String,
    /// The database, the collection and the `_id`'s BSON: the document the statement writes.
    key: Vec<u8>,
    /// The document's number in the batch, set by [`MongoSink::write_stmts`].
    doc: usize,
    stmt: Vec<u8>,
    del: bool,
    /// The record writes nothing: DDL.
    skip: bool,
    werr: Option<Fail>,
}

/// One bulk write: an update's or a delete's statements of a collection, by their index.
struct Cmd {
    db: String,
    coll: String,
    del: bool,
    stmts: Vec<usize>,
    bytes: usize,
}

impl MongoSink {
    /// The sink its params `p` set, on the registry's engine; nothing is sent until the first
    /// write or [`test`](MongoSink::test).
    ///
    /// # Errors
    ///
    /// The connection params refused (as [`new_client`]), a write concern of `w` below 1, a
    /// `database` or `collection` that cannot be one.
    pub fn new(registry: &Registry, p: &Conf) -> Result<MongoSink, String> {
        let mut wc = D::new();
        let w = p.write_concern.trim();
        if !w.is_empty() {
            match w.parse::<i64>() {
                Ok(n) if n < 1 => {
                    return Err(format!(
                        "write_concern: w {n}: unacknowledged writes cannot be checkpointed"
                    ));
                }
                Ok(n) => {
                    let n = i32::try_from(n)
                        .map_err(|_| format!("write_concern: w {n} is too large"))?;
                    wc.push("w", n);
                }
                Err(_) => wc.push("w", w),
            }
        }
        if p.journal {
            wc.push("j", true);
        }
        if !p.write_timeout.is_zero() {
            let ms = i64::try_from(p.write_timeout.as_millis()).unwrap_or(i64::MAX);
            wc.push("wtimeout", ms);
        }
        if p.database.contains(['/', '\\', '.', ' ', '"', '$', '\0']) {
            return Err(format!(
                "database: {:?} is not a database's name",
                p.database
            ));
        }
        if p.collection.starts_with('$') || p.collection.contains('\0') {
            return Err(format!(
                "collection: {:?} is not a collection's name",
                p.collection
            ));
        }
        let max_bytes = usize::try_from(p.max_request_bytes()).unwrap_or(usize::MAX);
        let client = new_client(registry, &p.conn)?;
        Ok(MongoSink {
            client,
            database: p.database.clone(),
            collection: p.collection.clone(),
            wc,
            max_bytes,
            max_doc_bytes: MAX_DOCUMENT_BYTES,
            max_ops: MAX_WRITE_OPS,
        })
    }

    /// The connection test: finds the primary, authenticates and pings it.
    ///
    /// # Errors
    ///
    /// Why the primary cannot be reached or pinged.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        self.client.ping(ctx, None).map_err(|e| e.to_string())
    }

    #[cfg(test)]
    pub(crate) fn wc_for_tests(&self) -> D {
        self.wc.clone()
    }

    #[cfg(test)]
    pub(crate) fn max_bytes_for_tests(&self) -> usize {
        self.max_bytes
    }

    /// The database and collection a namespace goes to.
    fn target(&self, ns: &str) -> Result<(String, String), String> {
        let (ns_db, ns_coll) = ns.split_once('.').unwrap_or(("", ns));
        let db = if self.database.is_empty() {
            ns_db
        } else {
            &self.database
        };
        let coll = if self.collection.is_empty() {
            ns_coll
        } else {
            &self.collection
        };
        if db.is_empty() || coll.is_empty() {
            return Err(format!(
                "the namespace {ns:?} names no database and collection (db.collection), and database or collection is not set"
            ));
        }
        Ok((db.to_owned(), coll.to_owned()))
    }

    /// The statement of `batch[idx]`, or why it cannot be written.
    fn build(&self, idx: usize, r: &Record) -> Result<Stmt, String> {
        let mut s = Stmt {
            idx,
            db: String::new(),
            coll: String::new(),
            key: Vec::new(),
            doc: 0,
            stmt: Vec::new(),
            del: false,
            skip: false,
            werr: None,
        };
        if r.op == Some(Op::Ddl) {
            s.skip = true;
            return Ok(s);
        }
        (s.db, s.coll) = self.target(&r.namespace)?;
        let id = id_of(r)?;
        let mut q = D::new();
        q.push("_id", Bson::Value(id.clone()));
        let q = marshal(&q).map_err(|e| format!("the _id: {e}"))?;
        s.key.reserve(
            s.db.len()
                .saturating_add(s.coll.len())
                .saturating_add(q.len())
                .saturating_add(2),
        );
        s.key.extend_from_slice(s.db.as_bytes());
        s.key.push(0);
        s.key.extend_from_slice(s.coll.as_bytes());
        s.key.push(0);
        s.key.extend_from_slice(&q);
        let q = Bson::RawValue(TYPE_DOCUMENT, q);
        if r.op == Some(Op::Delete) {
            s.del = true;
            let mut d = D::new();
            d.push("q", q);
            d.push("limit", 1i32);
            s.stmt = marshal(&d).map_err(|e| e.to_string())?;
            return Ok(s);
        }
        let Value::Map(row) = &r.after else {
            return Err(format!("the row is a {}, not a map", r.after.kind()));
        };
        let mut fields = Vec::with_capacity(row.len().saturating_add(1));
        fields.push(Field::new("_id", id));
        fields.extend(row.iter().filter(|f| f.name != "_id").cloned());
        let doc = marshal_value(&Value::Map(fields)).map_err(|e| e.to_string())?;
        if doc.len() > self.max_doc_bytes {
            return Err(format!(
                "the document is {} bytes, more than MongoDB's {}",
                doc.len(),
                self.max_doc_bytes
            ));
        }
        let mut d = D::new();
        d.push("q", q);
        d.push("u", Bson::RawValue(TYPE_DOCUMENT, doc));
        d.push("upsert", true);
        s.stmt = marshal(&d).map_err(|e| e.to_string())?;
        Ok(s)
    }

    /// Writes `stmts`, whose positions are their records' in the batch, each document's last.
    fn write_stmts(&self, ctx: &Ctx, stmts: &mut [Stmt]) -> Result<(), WriteError> {
        let docs: Vec<usize> = {
            let mut ids: HashMap<&[u8], usize> = HashMap::with_capacity(stmts.len());
            stmts
                .iter()
                .map(|s| {
                    let n = ids.len();
                    *ids.entry(&s.key).or_insert(n)
                })
                .collect()
        };
        let mut first = vec![usize::MAX; stmts.len()];
        let mut last = vec![usize::MAX; stmts.len()];
        for (i, (s, &d)) in stmts.iter_mut().zip(&docs).enumerate() {
            s.doc = d;
            if s.skip {
                continue;
            }
            if let Some(f) = first.get_mut(d)
                && *f == usize::MAX
            {
                *f = i;
            }
            if let Some(l) = last.get_mut(d) {
                *l = i;
            }
        }
        let send: Vec<usize> = (0..stmts.len())
            .filter(|&i| {
                stmts
                    .get(i)
                    .is_some_and(|s| !s.skip && last.get(s.doc) == Some(&i))
            })
            .collect();
        let stopped = self.send(ctx, stmts, &send);
        // The failed document whose first record comes first.
        let mut failed: Option<(usize, usize)> = None; // (its first record, the failed statement)
        for &i in &send {
            let Some(s) = stmts.get(i) else { continue };
            if s.werr.is_none() {
                continue;
            }
            let j = first.get(s.doc).copied().unwrap_or(i);
            if failed.is_none_or(|(fj, _)| j < fj) {
                failed = Some((j, i));
            }
        }
        let Some((j, i)) = failed else {
            return Ok(());
        };
        if stopped || j == i {
            let fail = stmts.get(i).and_then(|s| s.werr.clone());
            let idx = stmts.get(j).map_or(j, |s| s.idx);
            return Err(write_error(idx, fail));
        }
        match stmts.get_mut(j..) {
            Some(rest) => self.write_runs(ctx, rest),
            None => Ok(()),
        }
    }

    /// Writes `stmts` in order, in runs of distinct documents, and returns at the first record
    /// that fails.
    fn write_runs(&self, ctx: &Ctx, stmts: &mut [Stmt]) -> Result<(), WriteError> {
        let mut start = 0;
        while start < stmts.len() {
            let mut seen = HashSet::new();
            let mut run = Vec::new();
            let mut end = start;
            while let Some(s) = stmts.get_mut(end) {
                if !s.skip {
                    if !seen.insert(s.doc) {
                        break;
                    }
                    s.werr = None;
                    run.push(end);
                }
                end = end.saturating_add(1);
            }
            self.send(ctx, stmts, &run);
            for &i in &run {
                if let Some(s) = stmts.get(i)
                    && s.werr.is_some()
                {
                    return Err(write_error(s.idx, s.werr.clone()));
                }
            }
            start = end;
        }
        Ok(())
    }

    /// Groups `which` by collection and kind, in the order they first come, each group cut by
    /// `max_request_bytes` and the most statements.
    fn commands(&self, stmts: &[Stmt], which: &[usize]) -> Vec<Cmd> {
        let mut cmds: Vec<Cmd> = Vec::new();
        let mut open: HashMap<(&str, &str, bool), usize> = HashMap::new();
        for &i in which {
            let Some(s) = stmts.get(i) else { continue };
            let g = (s.db.as_str(), s.coll.as_str(), s.del);
            let fits = open.get(&g).and_then(|&c| cmds.get(c)).is_some_and(|c| {
                c.stmts.len() < self.max_ops
                    && c.bytes.saturating_add(s.stmt.len()) <= self.max_bytes
            });
            if !fits {
                open.insert(g, cmds.len());
                cmds.push(Cmd {
                    db: s.db.clone(),
                    coll: s.coll.clone(),
                    del: s.del,
                    stmts: Vec::new(),
                    bytes: 0,
                });
            }
            if let Some(c) = open.get(&g).and_then(|&c| cmds.get_mut(c)) {
                c.stmts.push(i);
                c.bytes = c.bytes.saturating_add(s.stmt.len());
            }
        }
        cmds
    }

    /// Writes `which` of `stmts`, whose documents are distinct, setting each failed one's
    /// `werr`. A command's error, or its write concern's, stops it: the statements of that
    /// command and of those not sent fail with it, and it returns true.
    fn send(&self, ctx: &Ctx, stmts: &mut [Stmt], which: &[usize]) -> bool {
        let cmds = self.commands(stmts, which);
        for (n, c) in cmds.iter().enumerate() {
            let (name, seq) = if c.del {
                ("delete", "deletes")
            } else {
                ("update", "updates")
            };
            let mut cmd = D::new();
            cmd.push(name, c.coll.as_str());
            cmd.push("ordered", false);
            if !self.wc.0.is_empty() {
                cmd.push("writeConcern", self.wc.clone());
            }
            let res = {
                let docs = c
                    .stmts
                    .iter()
                    .filter_map(|&i| stmts.get(i).map(|s| Raw(&s.stmt)))
                    .collect();
                let seqs = [Sequence { id: seq, docs }];
                self.client.run(ctx, None, &c.db, &cmd, &seqs)
            };
            let err = match res {
                Ok(reply) => {
                    let reply = Raw(&reply);
                    write_errors(c, stmts, reply);
                    write_concern_error(c, reply)
                }
                Err(e) => Some(command_error(c, &e)),
            };
            let Some(err) = err else { continue };
            for rest in cmds.get(n..).unwrap_or_default() {
                for &i in &rest.stmts {
                    if let Some(s) = stmts.get_mut(i)
                        && s.werr.is_none()
                    {
                        s.werr = Some(err.clone());
                    }
                }
            }
            return true;
        }
        false
    }
}

impl Sink for MongoSink {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    /// Writes the batch: each document's last record, upserts and deletes of each collection in
    /// one unordered bulk write (or several, by `max_request_bytes`), earlier records of a
    /// document covered by its last. When a document fails, the records from its first in the
    /// batch on are written again in runs of distinct documents, in order, to find the first
    /// record that fails, which the error names. A record that cannot be written (no `_id`, a
    /// row not a map, a document too large) fails for good, those before it written first.
    fn write(&self, ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        let mut stmts = Vec::with_capacity(batch.len());
        for (i, r) in batch.iter().enumerate() {
            match self.build(i, r) {
                Ok(s) => stmts.push(s),
                Err(e) => {
                    self.write_stmts(ctx, &mut stmts)?;
                    return Err(WriteError::at(i, e).permanent());
                }
            }
        }
        self.write_stmts(ctx, &mut stmts)
    }

    /// A job may write through several writers at once: a key goes to one writer, and the
    /// client's pool is shared.
    fn parallel_writes(&self) -> bool {
        true
    }
}

/// The `_id` `r`'s key makes: a key of one field its value, of several a document of them in
/// order, a tagged value or any other key the key itself; with no key, the row's `_id`.
fn id_of(r: &Record) -> Result<Value, String> {
    match &r.key {
        Value::Null => {
            let row = if r.op == Some(Op::Delete) || r.after.is_null() {
                &r.before
            } else {
                &r.after
            };
            match row.get("_id") {
                Some(id) if !id.is_null() => Ok(id.clone()),
                _ => Err("the record has no key, and its row no _id".to_owned()),
            }
        }
        Value::Map(fs) => {
            if fs.is_empty() {
                return Err("the record's key has no fields".to_owned());
            }
            for f in fs {
                if f.name.starts_with('$') {
                    // A tagged value, as {"$oid": ...}.
                    return Ok(r.key.clone());
                }
                if f.value.is_null() {
                    return Err(format!("the key's field {} is null", f.name));
                }
            }
            match fs.as_slice() {
                [f] => Ok(f.value.clone()),
                _ => Ok(r.key.clone()),
            }
        }
        k => Ok(k.clone()),
    }
}

/// The error naming record `idx`, of `fail`.
fn write_error(idx: usize, fail: Option<Fail>) -> WriteError {
    let fail = fail.unwrap_or_else(|| Fail {
        msg: "mongo: the write failed".to_owned(),
        permanent: false,
    });
    let e = WriteError::at(idx, fail.msg);
    if fail.permanent { e.permanent() } else { e }
}

/// Reads a reply's `writeErrors` into its statements' `werr`.
fn write_errors(c: &Cmd, stmts: &mut [Stmt], reply: Raw<'_>) {
    let Some(errs) = reply.lookup("writeErrors").and_then(|v| v.array()) else {
        return;
    };
    for we in errs {
        let Some(d) = we.document() else { continue };
        let Some(i) = d
            .lookup("index")
            .and_then(|x| x.int())
            .and_then(|i| usize::try_from(i).ok())
        else {
            continue;
        };
        let code = d.lookup("code").and_then(|x| x.int()).unwrap_or(0);
        let msg = d
            .lookup("errmsg")
            .and_then(|x| x.string_value())
            .map_or_else(|| "write error".to_owned(), std::borrow::Cow::into_owned);
        let Some(s) = c.stmts.get(i).and_then(|&i| stmts.get_mut(i)) else {
            continue;
        };
        s.werr = Some(Fail {
            msg: format!("mongo: {}.{}: {msg} ({code})", c.db, c.coll),
            permanent: !TRANSIENT_WRITE_CODES.contains(&code),
        });
    }
}

/// A reply's `writeConcernError`: the writes were made, not acknowledged as asked; a write made
/// again is the same, so it is retried.
fn write_concern_error(c: &Cmd, reply: Raw<'_>) -> Option<Fail> {
    let d = reply.lookup("writeConcernError")?;
    let d = d.document();
    let code = d
        .and_then(|d| d.lookup("code"))
        .and_then(|x| x.int())
        .unwrap_or(0);
    let msg = d
        .and_then(|d| d.lookup("errmsg"))
        .and_then(|x| x.string_value())
        .map_or_else(
            || "the write concern failed".to_owned(),
            std::borrow::Cow::into_owned,
        );
    Some(Fail {
        msg: format!(
            "mongo: {}.{}: the write concern: {msg} ({code})",
            c.db, c.coll
        ),
        permanent: false,
    })
}

/// A command's error, permanent when the command cannot pass as it is.
fn command_error(c: &Cmd, e: &Error) -> Fail {
    let permanent = matches!(e, Error::Command(ce) if PERMANENT_COMMAND_CODES.contains(&ce.code));
    Fail {
        msg: format!("mongo: {}.{}: {e}", c.db, c.coll),
        permanent,
    }
}
