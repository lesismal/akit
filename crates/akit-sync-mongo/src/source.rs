//! The source `mongo` (fit's `sync/mongo/source.go`, I189; fit's decisions of I182): a snapshot
//! of the collections by `_id`, then their change stream with `fullDocument`, from the stream's
//! start taken before the snapshot, so that the two overlap.
//!
//! A record's namespace is `db.collection`, its key `{"_id": ...}`, its after the document. The
//! position is canonical JSON: `{"token": <the resume token>}` once the stream is read; during
//! the snapshot `{"start": <the stream's start token>, "ns": "db.coll", "id": <the last _id>}`;
//! a job's chunk `{"id": ...}`. The snapshot reads each collection in the order of the names, by
//! `_id` with `find`'s `min` and `max` on the `_id` index, read concern `majority` after the
//! start's operation time; its last record carries the start token. Changes of a transaction
//! (`lsid` and `txnNumber`) carry its boundaries, its last record held until the next change is
//! of another or a request for changes comes back empty. `drop`, `rename` and `dropDatabase` are
//! `ddl` records. A cursor cut by a lost connection, a failover, a cursor the server timed out or
//! an error labelled `ResumableChangeStreamError` is opened again where it was, up to five times
//! in a row; a token the oplog no longer holds, or an invalidate, is an error asking for a new
//! snapshot. In a job the snapshot is split into ranges of `_id` from `count` and a sorted
//! `$sample`; with `snapshot: "never"` a job reads the stream until it is caught up.
//!
//! All of it runs on the pipeline's thread (or a job's reader threads), blocking on the client.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use akit_config::sync::{MAX_MONGO_BATCH_SIZE, MongoSource as Conf};
use akit_config::value::{Value as J, parse};
use akit_sync::json::append_string;
use akit_sync::{
    Chunk, Chunker, Ctx, Field, Kind, MAX_CHUNKS, Op, Record, Registry, Run, Source, Stopped, Time,
    Tx, Value,
};

use crate::conn::new_client;
use crate::wire::{
    Bson, Client, CommandError, Cursor, CursorOptions, D, Error, Raw, RawValue, TYPE_DOCUMENT,
    Timestamp, is_net_error, is_not_primary, marshal_value,
};

/// The source's retries of a cursor cut by a failover or a lost connection, before the error is
/// the pipeline's, which restarts it from its checkpoint.
const MAX_RETRIES: u32 = 5;
/// The first wait before a cursor is opened again, doubled at each retry.
const RETRY_BACKOFF: Duration = Duration::from_millis(100);
/// How long closing a cursor may take, even once the pipeline stops.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);
/// How many `_id`s are sampled for each chunk's bound.
const SAMPLE_FACTOR: usize = 4;
/// The databases a deployment's snapshot leaves out, as its change stream does.
const SYSTEM_DBS: [&str; 3] = ["admin", "config", "local"];

/// The errors of a change stream that cannot resume from its token.
const NO_RESUME_CODES: [i32; 3] = [
    286, // ChangeStreamHistoryLost
    280, // ChangeStreamFatalError
    260, // InvalidResumeToken
];

/// The codes of errors a cursor is opened again after, besides a connection's and a
/// not-primary's.
const RESUMABLE_CODES: [i32; 11] = [
    6,     // HostUnreachable
    7,     // HostNotFound
    43,    // CursorNotFound
    63,    // StaleShardVersion
    89,    // NetworkTimeout
    133,   // FailedToSatisfyReadPreference
    150,   // StaleEpoch
    234,   // RetryChangeStream
    237,   // CursorKilled
    9001,  // SocketException
    13388, // StaleConfig
];

/// The error of an invalidate event.
pub const INVALIDATED: &str = "mongo: the change stream is invalidated (its collection or database was dropped or renamed): a new snapshot is needed (the pipeline's snapshot, or a reset of its checkpoint)";

/// The source `mongo`.
#[derive(Debug)]
pub struct MongoSource {
    p: Conf,
    client: Client,
    /// The first wait before a cursor is opened again ([`RETRY_BACKOFF`]; a test's shorter).
    retry_backoff: Duration,
}

/// Whether `n` is a name: not empty, without a 0 byte or any of `bad`.
fn mongo_name(n: &str, bad: &str) -> bool {
    !n.is_empty() && !n.contains(|c: char| c == '\0' || bad.contains(c))
}

impl MongoSource {
    /// The source of `params`, its client on the registry's engine: the params checked, as fit
    /// checks them when it provisions the module; nothing is sent until it runs.
    ///
    /// # Errors
    ///
    /// What is wrong with the params, each error naming its field.
    pub fn new(registry: &Registry, params: &Conf) -> Result<MongoSource, String> {
        let client = new_client(registry, &params.conn)?;
        let mut errs = Vec::new();
        if !params.database.is_empty() && !mongo_name(&params.database, "/\\. \"$") {
            errs.push(format!(
                "database: {:?} is not a database's name",
                params.database
            ));
        }
        if !params.collections.is_empty() && params.database.is_empty() {
            errs.push("collections: collections needs database".to_owned());
        }
        for (i, c) in params.collections.iter().enumerate() {
            let twice = params.collections.iter().position(|x| x == c) != Some(i);
            if !mongo_name(c, "$") || c.starts_with("system.") || twice {
                errs.push(format!(
                    "collections[{i}]: {c:?} is not a collection's name, or is named twice"
                ));
            }
        }
        let timeout = client.options().timeout;
        if params.max_await() >= timeout {
            errs.push(format!(
                "max_await: max_await {:?} is not below timeout {timeout:?}",
                params.max_await()
            ));
        }
        if !errs.is_empty() {
            client.close();
            return Err(errs.join("; "));
        }
        Ok(MongoSource {
            p: params.clone(),
            client,
            retry_backoff: RETRY_BACKOFF,
        })
    }

    /// Checks that the source reaches a primary, authenticates, and that the deployment has
    /// change streams (fit's `Test`).
    ///
    /// # Errors
    ///
    /// The server's or the connection's error; a standalone server.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        self.client
            .ping(ctx, None)
            .map_err(|e| format!("mongo: {e}"))?;
        let r = self
            .client
            .run(ctx, None, "admin", &crate::doc! {"hello" => 1i32}, &[])
            .map_err(|e| format!("mongo: {e}"))?;
        let set = string_of(Raw(&r).lookup("setName"));
        if set.is_empty() && string_of(Raw(&r).lookup("msg")) != "isdbgrid" {
            return Err("mongo: the server is a standalone server: change streams need a replica set or a sharded cluster".to_owned());
        }
        Ok(())
    }

    fn batch_size(&self) -> i32 {
        i32::try_from(self.p.batch_size().min(MAX_MONGO_BATCH_SIZE)).unwrap_or(i32::MAX)
    }

    /// The change stream's target: the deployment, a database, or one collection; and the
    /// database the command goes to.
    fn target(&self) -> (&str, Bson) {
        match self.p.collections.as_slice() {
            _ if self.p.database.is_empty() => ("admin", Bson::Int32(1)),
            [c] => (&self.p.database, Bson::from(c.as_str())),
            _ => (&self.p.database, Bson::Int32(1)),
        }
    }

    /// Opens the change stream after `token`, or from now without one.
    fn open_stream(&self, ctx: &Ctx, token: Option<&[u8]>, batch: i32) -> Result<Cursor, Fail> {
        let mut cs = crate::doc! {"fullDocument" => self.p.full_document()};
        if self.p.before() != "off" {
            cs.push("fullDocumentBeforeChange", self.p.before());
        }
        if let Some(t) = token {
            cs.push("resumeAfter", Bson::Raw(t.to_vec()));
        }
        if self.p.database.is_empty() {
            cs.push("allChangesForCluster", true);
        }
        let mut pipeline = vec![Bson::Document(crate::doc! {"$changeStream" => cs})];
        if self.p.collections.len() > 1 {
            let colls: Vec<Bson> = self
                .p
                .collections
                .iter()
                .map(|c| Bson::from(c.as_str()))
                .collect();
            let ops = vec![Bson::from("invalidate"), Bson::from("dropDatabase")];
            pipeline.push(Bson::Document(
                crate::doc! {"$match" => crate::doc! {"$or" => vec![
                    crate::doc! {"ns.coll" => crate::doc! {"$in" => colls}},
                    crate::doc! {"operationType" => crate::doc! {"$in" => ops}},
                ]}},
            ));
        }
        let (db, agg) = self.target();
        let cmd = crate::doc! {
            "aggregate" => agg,
            "pipeline" => pipeline,
            "cursor" => crate::doc! {"batchSize" => batch},
        };
        let o = CursorOptions {
            batch_size: self.batch_size(),
            max_await: self.p.max_await(),
        };
        self.client
            .cursor(ctx, None, db, &cmd, o)
            .map_err(Fail::wire)
    }

    /// The change stream's token now, which the stream resumes from after the snapshot: what
    /// changes while it is read is read again from the stream.
    fn start_token(&self, ctx: &Ctx) -> Result<Vec<u8>, String> {
        let mut cur = self.open_stream(ctx, None, 0).map_err(|f| f.msg)?;
        let tok = cur.post_batch_resume_token().map(|t| t.0.to_vec());
        close_cursor(&mut cur);
        tok.ok_or_else(|| "mongo: the change stream answered without a resume token".to_owned())
    }

    /// Whether a cursor cut by `f` is to be opened again, after a backoff, counting failures.
    fn retry(&self, ctx: &Ctx, f: &Fail, failures: &mut u32) -> bool {
        if ctx.is_done() || !f.resumable || *failures >= MAX_RETRIES {
            return false;
        }
        let wait = self
            .retry_backoff
            .saturating_mul(2u32.saturating_pow(*failures));
        *failures = failures.saturating_add(1);
        !ctx.wait(wait)
    }

    /// Reads the documents of every collection, in the order of their namespaces, each by
    /// `_id`, from where `pos` says; the last record of all carries the stream's start as its
    /// position, so that a restart after it reads the stream.
    ///
    /// The stream's start token can be past writes the primary has applied but a majority has
    /// not yet: a snapshot read at the majority's point then would not see them, and the
    /// stream, starting after them, would not either. So the snapshot reads with
    /// `afterClusterTime` at an operation time taken after the start, which waits until the
    /// majority's point has reached it.
    fn snapshot(&self, ctx: &Ctx, run: &Run<'_>, start: &str, pos: &Pos) -> Result<(), String> {
        let after = self.operation_time(ctx)?;
        let nss = self.namespaces(ctx)?;
        let mut held: Option<Record> = None;
        for ns in &nss {
            if *ns < pos.ns {
                continue;
            }
            let mut lo = None;
            if *ns == pos.ns
                && let Some(id) = &pos.id
            {
                lo = Some(
                    Value::from_json(id)
                        .map_err(|e| format!("mongo: the checkpoint's _id {id}: {e}"))?,
                );
            }
            let skip = lo.is_some();
            let pos_of = |id: &str| pos_json(None, Some(start), ns, Some(id));
            let mut each = |rec: Record| {
                if let Some(h) = held.take() {
                    run.emit(h).map_err(|e| e.to_string())?;
                }
                held = Some(rec);
                Ok(())
            };
            self.scan(ctx, ns, after, lo, skip, None, &pos_of, &mut each)?;
        }
        if let Some(mut h) = held {
            h.position = Some(pos_json(Some(start), None, "", None));
            run.emit(h).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// The server's operation time now, as a command's answer gives it; `None` from a server
    /// that gives none.
    fn operation_time(&self, ctx: &Ctx) -> Result<Option<Timestamp>, String> {
        let r = self
            .client
            .run(ctx, None, "admin", &crate::doc! {"ping" => 1i32}, &[])
            .map_err(|e| format!("mongo: {e}"))?;
        Ok(Raw(&r)
            .lookup("operationTime")
            .and_then(RawValue::timestamp))
    }

    /// Reads the documents of collection `ns` in `_id` order, from `lo` (after it with `skip`)
    /// to before `hi` (`None`: unbounded), handing each record, its position made by `pos_of`,
    /// to `each`. A cursor cut by a failover, or timed out while the pipeline held it, is opened
    /// again after the last `_id` read.
    #[allow(clippy::too_many_arguments)]
    fn scan(
        &self,
        ctx: &Ctx,
        ns: &str,
        after: Option<Timestamp>,
        mut lo: Option<Value>,
        mut skip: bool,
        hi: Option<&Value>,
        pos_of: &dyn Fn(&str) -> String,
        each: &mut dyn FnMut(Record) -> Result<(), String>,
    ) -> Result<(), String> {
        let (db, coll) = ns_parts(ns);
        let mut failures = 0;
        loop {
            let mut rc = crate::doc! {"level" => "majority"};
            if let Some(ts) = after {
                rc.push("afterClusterTime", ts);
            }
            let mut cmd = crate::doc! {
                "find" => coll,
                "filter" => D::new(),
                "sort" => crate::doc! {"_id" => 1i32},
                "hint" => crate::doc! {"_id" => 1i32},
                "batchSize" => self.batch_size(),
                "readConcern" => rc,
            };
            if let Some(v) = &lo {
                cmd.push("min", crate::doc! {"_id" => v.clone()});
            }
            if let Some(v) = hi {
                cmd.push("max", crate::doc! {"_id" => v.clone()});
            }
            let o = CursorOptions {
                batch_size: self.batch_size(),
                max_await: Duration::ZERO,
            };
            let err = match self.client.cursor(ctx, None, db, &cmd, o) {
                Err(e) => e,
                Ok(mut cur) => {
                    let r = loop {
                        let v = match cur.next(ctx, None) {
                            Err(e) => break Err(e),
                            Ok(None) => break Ok(()),
                            Ok(Some(d)) => d.value(),
                        };
                        failures = 0;
                        let v = match v {
                            Ok(v) => v,
                            Err(e) => {
                                close_cursor(&mut cur);
                                return Err(format!("mongo: reading {ns}: {e}"));
                            }
                        };
                        let id = v.get("_id").cloned().unwrap_or_default();
                        if skip && lo.as_ref() == Some(&id) {
                            continue;
                        }
                        let id_json = json_of(&id)?;
                        lo = Some(id.clone());
                        skip = true;
                        let mut rec = record(ns);
                        rec.op = Some(Op::Insert);
                        rec.key = Value::Map(vec![Field::new("_id", id)]);
                        rec.after = v;
                        rec.position = Some(pos_of(&id_json));
                        if let Err(e) = each(rec) {
                            close_cursor(&mut cur);
                            return Err(e);
                        }
                    };
                    close_cursor(&mut cur);
                    match r {
                        Ok(()) => return Ok(()),
                        Err(e) => e,
                    }
                }
            };
            let f = Fail::of(&err);
            if !self.retry(ctx, &f, &mut failures) {
                if ctx.is_done() {
                    return Err(Stopped.to_string());
                }
                return Err(format!("mongo: reading {ns}: {err}"));
            }
        }
    }

    /// The collections the source reads, as `db.collection`, sorted.
    fn namespaces(&self, ctx: &Ctx) -> Result<Vec<String>, String> {
        let mut nss = Vec::new();
        if !self.p.collections.is_empty() {
            for c in &self.p.collections {
                nss.push(format!("{}.{c}", self.p.database));
            }
            nss.sort();
            return Ok(nss);
        }
        let mut dbs = vec![self.p.database.clone()];
        if self.p.database.is_empty() {
            let cmd = crate::doc! {"listDatabases" => 1i32, "nameOnly" => true, "authorizedDatabases" => true};
            let r = self
                .client
                .run(ctx, None, "admin", &cmd, &[])
                .map_err(|e| format!("mongo: listing the databases: {e}"))?;
            dbs.clear();
            let list = Raw(&r)
                .lookup("databases")
                .and_then(RawValue::array)
                .unwrap_or_default();
            for d in list {
                let name = string_of(d.document().and_then(|d| d.lookup("name")));
                if !SYSTEM_DBS.contains(&name.as_str()) {
                    dbs.push(name);
                }
            }
        }
        for db in &dbs {
            let cmd = crate::doc! {
                "listCollections" => 1i32,
                "filter" => crate::doc! {"type" => "collection"},
                "nameOnly" => true,
                "authorizedCollections" => true,
            };
            let what = |e: Error| format!("mongo: listing the collections of {db}: {e}");
            let mut cur = self
                .client
                .cursor(ctx, None, db, &cmd, CursorOptions::default())
                .map_err(what)?;
            let r = loop {
                match cur.next(ctx, None) {
                    Err(e) => break Err(what(e)),
                    Ok(None) => break Ok(()),
                    Ok(Some(d)) => {
                        let name = string_of(d.lookup("name"));
                        if !name.starts_with("system.") {
                            nss.push(format!("{db}.{name}"));
                        }
                    }
                }
            };
            close_cursor(&mut cur);
            r?;
        }
        nss.sort();
        Ok(nss)
    }

    /// At most `k - 1` `_id`s splitting collection `ns` into `k` ranges of about as many
    /// documents, from a sample, in canonical JSON.
    fn bounds(&self, ctx: &Ctx, ns: &str, k: usize) -> Result<Vec<String>, String> {
        let (db, coll) = ns_parts(ns);
        let size = i64::try_from(k.saturating_mul(SAMPLE_FACTOR)).unwrap_or(i64::MAX);
        let cmd = crate::doc! {
            "aggregate" => coll,
            "pipeline" => vec![
                crate::doc! {"$sample" => crate::doc! {"size" => size}},
                crate::doc! {"$project" => crate::doc! {"_id" => 1i32}},
                crate::doc! {"$sort" => crate::doc! {"_id" => 1i32}},
            ],
            "allowDiskUse" => true,
            "cursor" => D::new(),
        };
        let what = |e: String| format!("mongo: sampling {ns}: {e}");
        let mut cur = self
            .client
            .cursor(ctx, None, db, &cmd, CursorOptions::default())
            .map_err(|e| what(e.to_string()))?;
        let mut ids = Vec::new();
        let r = loop {
            match cur.next(ctx, None) {
                Err(e) => break Err(what(e.to_string())),
                Ok(None) => break Ok(()),
                Ok(Some(d)) => match d.value() {
                    Ok(v) => ids.push(v.get("_id").cloned().unwrap_or_default()),
                    Err(e) => break Err(what(e.to_string())),
                },
            }
        };
        close_cursor(&mut cur);
        r?;
        let mut out = Vec::new();
        let mut last: Option<&Value> = None;
        for j in 1..k {
            let i = j.saturating_mul(ids.len()).checked_div(k).unwrap_or(0);
            let Some(id) = ids.get(i) else { continue };
            if i == 0 || last == Some(id) {
                continue;
            }
            last = Some(id);
            out.push(json_of(id)?);
        }
        Ok(out)
    }
}

impl Source for MongoSource {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    /// Reads the snapshot, unless the checkpoint is past it or `snapshot` is `never`, then the
    /// change stream.
    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        let pos = match &run.from {
            Some(f) => Pos::parse(f).map_err(|e| format!("mongo: the checkpoint {f}: {e}"))?,
            None => Pos::default(),
        };
        let start = if let Some(t) = &pos.token {
            Some(token_of(t)?)
        } else if let Some(s) = &pos.start {
            let (start, doc) = token_of(s)?;
            self.snapshot(ctx, run, &start, &pos)?;
            Some((start, doc))
        } else if let Some(f) = &run.from {
            return Err(format!(
                "mongo: the checkpoint {f} has neither a token nor a snapshot's start"
            ));
        } else if self.p.snapshot_initial() {
            let tok = self.start_token(ctx)?;
            let start = json_of(
                &Raw(&tok)
                    .value()
                    .map_err(|e| format!("mongo: the change stream's token: {e}"))?,
            )?;
            // The stream's start with the snapshot not begun is the pipeline's checkpoint
            // before its first record: a run killed before the next reads the snapshot again
            // and streams from this start, replaying the changes since over it, rather than
            // from a later one, which would lose them.
            run.save_start(&pos_json(None, Some(&start), "", None))?;
            self.snapshot(ctx, run, &start, &Pos::default())?;
            Some((start, tok))
        } else {
            None
        };
        let mut st = Streamer {
            s: self,
            run,
            token: start.map(|(_, doc)| doc),
            held: None,
        };
        st.run(ctx)
    }

    fn chunker(&self) -> Option<&dyn Chunker> {
        Some(self)
    }
}

impl Chunker for MongoSource {
    /// Splits a job's snapshot into ranges of `_id`: each collection into as many as its count
    /// needs, bounded by a sorted sample of its `_id`s. None with `snapshot: "never"`, whose job
    /// reads the change stream.
    fn chunks(&self, ctx: &Ctx) -> Result<Vec<Chunk>, String> {
        if !self.p.snapshot_initial() {
            return Ok(Vec::new());
        }
        let nss = self.namespaces(ctx)?;
        if nss.len() > MAX_CHUNKS {
            return Err(format!(
                "mongo: {} collections, past the {MAX_CHUNKS} chunks a job may have",
                nss.len()
            ));
        }
        let per = i64::try_from(self.p.chunk_documents())
            .unwrap_or(i64::MAX)
            .max(1);
        let mut plan = Vec::new();
        for (i, ns) in nss.iter().enumerate() {
            let (db, coll) = ns_parts(ns);
            let r = self
                .client
                .run(ctx, None, db, &crate::doc! {"count" => coll}, &[])
                .map_err(|e| format!("mongo: counting {ns}: {e}"))?;
            let n = Raw(&r)
                .lookup("n")
                .and_then(RawValue::int)
                .unwrap_or(0)
                .max(0);
            let after = nss.len().saturating_sub(i).saturating_sub(1);
            let room = MAX_CHUNKS.saturating_sub(plan.len()).saturating_sub(after);
            let need = n
                .saturating_add(per.saturating_sub(1))
                .checked_div(per)
                .unwrap_or(0);
            let k = usize::try_from(need.max(1)).unwrap_or(usize::MAX).min(room);
            let bounds = if k > 1 {
                self.bounds(ctx, ns, k)?
            } else {
                Vec::new()
            };
            let k = bounds.len().saturating_add(1);
            let k64 = i64::try_from(k).unwrap_or(i64::MAX);
            let (each, rest) = (
                n.checked_div(k64).unwrap_or(0),
                n.checked_rem(k64).unwrap_or(0),
            );
            for j in 0..k {
                let extra = i64::from(i64::try_from(j).unwrap_or(i64::MAX) < rest);
                plan.push(Chunk {
                    namespace: ns.clone(),
                    lo: j.checked_sub(1).and_then(|p| bounds.get(p)).cloned(),
                    hi: bounds.get(j).cloned(),
                    rows: each.saturating_add(extra),
                });
            }
        }
        Ok(plan)
    }

    /// Reads a range of `_id` of a collection, after `from`'s `_id` when it is set.
    fn read_chunk(
        &self,
        ctx: &Ctx,
        chunk: &Chunk,
        from: Option<&str>,
        emit: &mut dyn FnMut(Record) -> Result<(), Stopped>,
    ) -> Result<(), String> {
        let value = |b: &Option<String>| -> Result<Option<Value>, String> {
            b.as_deref()
                .map(|b| {
                    Value::from_json(b).map_err(|e| format!("mongo: the chunk's bound {b}: {e}"))
                })
                .transpose()
        };
        let mut lo = value(&chunk.lo)?;
        let hi = value(&chunk.hi)?;
        let mut skip = false;
        if let Some(f) = from {
            let p = Pos::parse(f).map_err(|e| format!("mongo: the chunk's position {f}: {e}"))?;
            if p.id.is_some() {
                lo = value(&p.id)?;
                skip = true;
            }
        }
        let pos_of = |id: &str| pos_json(None, None, "", Some(id));
        let mut each = |r: Record| emit(r).map_err(|e| e.to_string());
        self.scan(
            ctx,
            &chunk.namespace,
            None,
            lo,
            skip,
            hi.as_ref(),
            &pos_of,
            &mut each,
        )
    }
}

/// A position read: the JSON of its token, start and `_id`, and its namespace.
#[derive(Debug, Default)]
struct Pos {
    token: Option<String>,
    start: Option<String>,
    ns: String,
    id: Option<String>,
}

impl Pos {
    /// Reads a position as Go's `json.Unmarshal` reads it into fit's struct: the names in any
    /// case, null as left out.
    fn parse(s: &str) -> Result<Pos, String> {
        let J::Object(ms) = parse(s).map_err(|e| e.to_string())? else {
            return Err("not an object".to_owned());
        };
        let mut p = Pos::default();
        for (k, v) in ms {
            let raw = || (!matches!(v, J::Null)).then(|| v.to_json());
            match k.to_ascii_lowercase().as_str() {
                "token" => p.token = raw(),
                "start" => p.start = raw(),
                "id" => p.id = raw(),
                "ns" => match &v {
                    J::String(s) => p.ns.clone_from(s),
                    J::Null => p.ns.clear(),
                    _ => return Err("ns is not a string".to_owned()),
                },
                _ => {}
            }
        }
        Ok(p)
    }
}

/// A position's JSON, its parts in fit's order, those empty left out; `token`, `start` and `id`
/// are canonical JSON already.
fn pos_json(token: Option<&str>, start: Option<&str>, ns: &str, id: Option<&str>) -> String {
    let mut b = String::from("{");
    let sep = |b: &mut String| {
        if b.len() > 1 {
            b.push(',');
        }
    };
    if let Some(t) = token {
        sep(&mut b);
        let _ = write!(b, "\"token\":{t}");
    }
    if let Some(s) = start {
        sep(&mut b);
        let _ = write!(b, "\"start\":{s}");
    }
    if !ns.is_empty() {
        sep(&mut b);
        b.push_str("\"ns\":");
        append_string(&mut b, ns);
    }
    if let Some(id) = id {
        sep(&mut b);
        let _ = write!(b, "\"id\":{id}");
    }
    b.push('}');
    b
}

/// A token of a checkpoint, from its canonical JSON: the JSON again (compact) and the document.
fn token_of(json: &str) -> Result<(String, Vec<u8>), String> {
    let bad = |e: String| format!("mongo: the checkpoint's token: {e}");
    let v = Value::from_json(json).map_err(bad)?;
    if v.kind() != Kind::Map {
        return Err(bad(format!("{} is not a document", json.trim())));
    }
    let doc = marshal_value(&v).map_err(|e| bad(e.to_string()))?;
    Ok((json_of(&v)?, doc))
}

/// A record of the source, of namespace `ns`.
fn record(ns: &str) -> Record {
    let mut r = Record::default();
    "mongo".clone_into(&mut r.source);
    ns.clone_into(&mut r.namespace);
    r
}

/// A value read from BSON in canonical JSON.
fn json_of(v: &Value) -> Result<String, String> {
    v.to_json().map_err(|e| format!("mongo: {e}"))
}

/// A string value, or empty.
fn string_of(v: Option<RawValue<'_>>) -> String {
    v.and_then(RawValue::string_value)
        .map(std::borrow::Cow::into_owned)
        .unwrap_or_default()
}

/// Splits `db.collection`.
fn ns_parts(ns: &str) -> (&str, &str) {
    ns.split_once('.').unwrap_or((ns, ""))
}

/// Closes `cur`, even once the pipeline stops.
fn close_cursor(cur: &mut Cursor) {
    let _ = cur.close(&Ctx::new(), Instant::now().checked_add(CLOSE_TIMEOUT));
}

/// An error of a cursor: what it says, and whether the cursor may be opened again after it.
#[derive(Debug)]
struct Fail {
    msg: String,
    resumable: bool,
}

impl Fail {
    /// A change stream's error, saying what it means.
    fn wire(e: Error) -> Fail {
        let msg = match &e {
            Error::Command(ce) if NO_RESUME_CODES.contains(&ce.code) => format!(
                "mongo: the change stream cannot resume from the checkpoint's token, which the oplog no longer holds or which is not of this stream: a new snapshot is needed (the pipeline's snapshot, or a reset of its checkpoint): {e}"
            ),
            _ => format!("mongo: {e}"),
        };
        Fail {
            msg,
            resumable: resumable(&e),
        }
    }

    /// A snapshot's error, for its retry alone.
    fn of(e: &Error) -> Fail {
        Fail {
            msg: String::new(),
            resumable: resumable(e),
        }
    }

    /// An error no retry cures.
    fn msg(msg: String) -> Fail {
        Fail {
            msg,
            resumable: false,
        }
    }
}

/// Whether a cursor cut by `e` can be opened again where it was: a failover, a connection
/// lost, a cursor the server timed out.
fn resumable(e: &Error) -> bool {
    if is_net_error(e) || is_not_primary(e) {
        return true;
    }
    matches!(e, Error::Command(CommandError { code, labels, .. })
        if RESUMABLE_CODES.contains(code) || labels.iter().any(|l| l == "ResumableChangeStreamError"))
}

/// Reads a change stream.
struct Streamer<'s, 'r, 'a> {
    s: &'s MongoSource,
    run: &'r Run<'a>,
    /// Where the stream is opened again after: the last event's token, or the last batch's
    /// post-batch token.
    token: Option<Vec<u8>>,
    /// A transaction's record, held until the next tells whether it is the transaction's last.
    held: Option<Record>,
}

impl Streamer<'_, '_, '_> {
    fn run(&mut self, ctx: &Ctx) -> Result<(), String> {
        let mut failures = 0;
        loop {
            let r = match self
                .s
                .open_stream(ctx, self.token.as_deref(), self.s.batch_size())
            {
                Ok(mut cur) => {
                    let r = self.follow(ctx, &mut cur, &mut failures);
                    close_cursor(&mut cur);
                    r
                }
                Err(f) => Err(f),
            };
            let f = match r {
                Ok(()) => return self.flush(),
                Err(f) => f,
            };
            if ctx.is_done() {
                return Err(Stopped.to_string());
            }
            if !self.s.retry(ctx, &f, &mut failures) {
                if ctx.is_done() {
                    return Err(Stopped.to_string());
                }
                return Err(f.msg);
            }
        }
    }

    /// Reads `cur`'s batches, until an error, or, in a job, until a batch asked for is empty:
    /// the stream is caught up.
    fn follow(&mut self, ctx: &Ctx, cur: &mut Cursor, failures: &mut u32) -> Result<(), Fail> {
        let mut asked = false;
        loop {
            for ev in cur.batch() {
                let (rec, tx) = event(ev).map_err(Fail::msg)?;
                if let Some(id) = ev.lookup("_id").and_then(RawValue::document) {
                    self.token = Some(id.0.to_vec());
                }
                if let Some(rec) = rec {
                    self.push(rec, tx).map_err(Fail::msg)?;
                }
            }
            if let Some(t) = cur.post_batch_resume_token() {
                self.token = Some(t.0.to_vec());
            }
            if cur.batch_len() == 0 && asked {
                // Nothing more came while the server waited: a transaction held has ended.
                self.flush().map_err(Fail::msg)?;
                if self.run.once {
                    return Ok(());
                }
            }
            if !cur.next_batch(ctx, None).map_err(Fail::wire)? {
                return Err(Fail::msg(
                    "mongo: the server closed the change stream's cursor".to_owned(),
                ));
            }
            asked = true;
            *failures = 0;
        }
    }

    fn emit(&self, r: Record) -> Result<(), String> {
        self.run.emit(r).map_err(|e| e.to_string())
    }

    /// Hands `rec` on, of transaction `tx` (empty for none): a transaction's record is held
    /// until the next record tells whether it is the last.
    fn push(&mut self, mut rec: Record, tx: String) -> Result<(), String> {
        if let Some(mut h) = self.held.take() {
            h.tx.last = h.tx.id != tx;
            let last = h.tx.last;
            self.emit(h)?;
            if !tx.is_empty() && !last {
                rec.tx = Tx {
                    id: tx,
                    first: false,
                    last: false,
                };
                self.held = Some(rec);
                return Ok(());
            }
        }
        if tx.is_empty() {
            return self.emit(rec);
        }
        rec.tx = Tx {
            id: tx,
            first: true,
            last: false,
        };
        self.held = Some(rec);
        Ok(())
    }

    /// Hands on the record held, the last of its transaction.
    fn flush(&mut self) -> Result<(), String> {
        match self.held.take() {
            Some(mut h) => {
                h.tx.last = true;
                self.emit(h)
            }
            None => Ok(()),
        }
    }
}

/// A change event's record, and its transaction's ID; no record for an event passed over.
fn event(ev: Raw<'_>) -> Result<(Option<Record>, String), String> {
    let op = string_of(ev.lookup("operationType"));
    let id = match ev.lookup("_id") {
        Some(v) if v.typ == TYPE_DOCUMENT => Raw(v.data),
        _ => {
            return Err(
                "mongo: a change event without its resume token: a pipeline may not change or remove _id"
                    .to_owned(),
            );
        }
    };
    if op == "invalidate" {
        return Err(INVALIDATED.to_owned());
    }
    let bad = |e: Error| format!("mongo: a change event: {e}");
    let tok = json_of(&id.value().map_err(bad)?)?;
    let ns = event_ns(ev.lookup("ns").and_then(RawValue::document));
    let mut rec = record(&ns);
    rec.position = Some(pos_json(Some(&tok), None, "", None));
    if let Some(t) = ev.lookup("wallTime").and_then(RawValue::time) {
        rec.commit_time = Some(t);
    } else if let Some(ts) = ev.lookup("clusterTime").and_then(RawValue::timestamp) {
        rec.commit_time = Some(Time::utc(i64::from(ts.t), 0));
    }
    let doc = |field: &str| -> Result<Value, String> {
        match ev.lookup(field) {
            Some(v) if v.typ == TYPE_DOCUMENT => Raw(v.data).value().map_err(bad),
            _ => Ok(Value::Null),
        }
    };
    match op.as_str() {
        "insert" | "update" | "replace" | "delete" => {
            let Some(id) = doc("documentKey")?.get("_id").cloned() else {
                return Err(format!(
                    "mongo: a change event of {ns} without documentKey._id"
                ));
            };
            rec.key = Value::Map(vec![Field::new("_id", id)]);
            rec.before = doc("fullDocumentBeforeChange")?;
            rec.op = Some(match op.as_str() {
                "insert" => Op::Insert,
                "delete" => Op::Delete,
                _ => Op::Update,
            });
            if op != "delete" {
                rec.after = doc("fullDocument")?;
                if rec.after.is_null() {
                    // Deleted since, or without its post-image.
                    return Ok((None, String::new()));
                }
            }
        }
        _ => {
            // drop, rename, dropDatabase, and what else the server reports.
            let mut f = vec![
                Field::new("operationType", Value::String(op.clone())),
                Field::new("ns", Value::String(ns)),
            ];
            if let Some(to) = ev.lookup("to") {
                f.push(Field::new("to", Value::String(event_ns(to.document()))));
            }
            rec.op = Some(Op::Ddl);
            rec.after = Value::Map(f);
        }
    }
    Ok((Some(rec), tx_id(ev)))
}

/// An event's `ns` as `db.collection`, or `db` alone.
fn event_ns(ns: Option<Raw<'_>>) -> String {
    let db = string_of(ns.and_then(|n| n.lookup("db")));
    match ns
        .and_then(|n| n.lookup("coll"))
        .and_then(RawValue::string_value)
    {
        Some(coll) => format!("{db}.{coll}"),
        None => db,
    }
}

/// Names an event's transaction, empty when it is in none: its session's ID in hex and its
/// number in the session.
fn tx_id(ev: Raw<'_>) -> String {
    let Some(n) = ev.lookup("txnNumber").and_then(RawValue::int) else {
        return String::new();
    };
    let id = ev
        .lookup("lsid")
        .and_then(RawValue::document)
        .and_then(|l| l.lookup("id"))
        .and_then(RawValue::binary)
        .map_or(&[][..], |(_, d)| d);
    let mut s = String::with_capacity(id.len().saturating_mul(2).saturating_add(21));
    for b in id {
        let _ = write!(s, "{b:02x}");
    }
    let _ = write!(s, ":{n}");
    s
}

#[cfg(test)]
#[path = "source_fake.rs"]
mod fake;
#[cfg(test)]
#[path = "source_tests.rs"]
mod tests;
