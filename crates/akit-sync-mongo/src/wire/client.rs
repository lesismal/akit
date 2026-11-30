//! The client (fit's `client.go`): the primary found and found again, a bounded pool of
//! connections to it, commands sent at most twice, and cursors.
//!
//! The primary is found when it is first needed: the seeds are asked in turn, then the members
//! they name, the primary a secondary names first; a round that finds none waits 100 ms, then
//! twice as long each time up to 1 s, for at most the server selection timeout. A server of
//! another replica set than the one asked for is not taken. There is no monitoring thread: the
//! primary is looked for again only when a connection to it fails or it answers that it is not
//! the primary, and the idle connections to the old one are dropped then.

use std::collections::VecDeque;
use std::fmt;
use std::ops::Range;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use akio::tls::ClientConfig;
use akit_sync::Ctx;
use akit_sync_net::Net;

use super::bson::{Raw, TYPE_DOCUMENT};
use super::conn::{Conn, Hello, after, earliest, passed, tls_config};
use super::encode::{Bson, D};
use super::errors::{Error, is_net_error, is_not_primary, other};
use super::msg::Sequence;
use super::scram::SaltCache;
use super::uri::{Options, with_port};

/// The most members named by servers a client remembers, after its seeds.
const MAX_KNOWN: usize = 64;
/// The most servers' errors a failed search for the primary reports.
const MAX_ERRS: usize = 8;
/// The first wait between two rounds of the search for the primary, and the longest.
const FIRST_WAIT: Duration = Duration::from_millis(100);
const LAST_WAIT: Duration = Duration::from_secs(1);

/// What the client's callers share.
struct State {
    closed: bool,
    /// The primary's address; empty until found.
    primary: String,
    /// Advanced when the primary is lost.
    generation: u64,
    idle: Vec<Conn>,
    /// The members servers named, after the seeds.
    known: Vec<String>,
    /// The connections taken, of `max_conns`.
    used: usize,
}

struct Inner {
    o: Options,
    net: Net,
    tls: Option<ClientConfig>,
    salts: SaltCache,
    st: Mutex<State>,
    /// Signalled when a connection is given back, the client closes, or a waiter's context is
    /// done.
    cv: Condvar,
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A client of a replica set's primary (or a standalone server's, or a mongos'), which it finds
/// and finds again when it changes, over a bounded pool of connections. Its methods block the
/// calling thread (a source's, a sink's: never an I/O thread), each within the [`Ctx`] and the
/// deadline it is given; it is shared by threads as it is, or cloned.
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("options", &self.inner.o)
            .finish_non_exhaustive()
    }
}

/// A cursor's `getMore` settings.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CursorOptions {
    /// The documents a `getMore` asks for; 0 is the server's choice.
    pub batch_size: i32,
    /// How long a `getMore` of a tailable await cursor (a change stream's) waits for documents;
    /// zero is the server's choice.
    pub max_await: Duration,
}

impl Client {
    /// A client of `o`, its connections dialled by `net`'s engine; it connects when first used.
    /// The TLS files are read now.
    ///
    /// # Errors
    ///
    /// No hosts, or TLS files that cannot be read.
    pub fn new(net: Net, o: Options) -> Result<Client, Error> {
        if o.hosts.is_empty() {
            return Err(other("no hosts"));
        }
        let mut o = o.with_defaults();
        let mut hosts: Vec<String> = Vec::with_capacity(o.hosts.len());
        for h in &o.hosts {
            let h = with_port(h.trim());
            if !hosts.contains(&h) {
                hosts.push(h);
            }
        }
        o.hosts = hosts;
        let tls = o.tls.as_ref().map(tls_config).transpose()?;
        Ok(Client {
            inner: Arc::new(Inner {
                o,
                net,
                tls,
                salts: SaltCache::new(),
                st: Mutex::new(State {
                    closed: false,
                    primary: String::new(),
                    generation: 0,
                    idle: Vec::new(),
                    known: Vec::new(),
                    used: 0,
                }),
                cv: Condvar::new(),
            }),
        })
    }

    /// The client's options, with their defaults.
    #[must_use]
    pub fn options(&self) -> &Options {
        &self.inner.o
    }

    /// Closes the idle connections; those in use close when they are given back, and the
    /// calls after it fail with [`Error::Closed`].
    pub fn close(&self) {
        let idle = {
            let mut st = self.inner.lock();
            st.closed = true;
            std::mem::take(&mut st.idle)
        };
        self.inner.cv.notify_all();
        for mut c in idle {
            c.close();
        }
    }

    /// The primary's address, finding it when it is not known.
    ///
    /// # Errors
    ///
    /// As [`run`](Client::run)'s finding of the primary.
    pub fn primary(&self, ctx: &Ctx, deadline: Option<Instant>) -> Result<String, Error> {
        let c = self.acquire(ctx, deadline)?;
        let addr = c.addr().to_owned();
        self.release(c, None);
        Ok(addr)
    }

    /// Sends `cmd` to database `db` on the primary, with the document sequences `seqs`, and
    /// returns the answer. When the primary is gone (a connection's error, or an answer that it
    /// is not the primary) the command is sent once more to the primary found then: a write may
    /// so be applied twice, which sync's writes, upserts and deletes by key, allow. `deadline`
    /// bounds the whole call; each round trip without one is bounded by the options' timeout.
    ///
    /// # Errors
    ///
    /// [`Error::Command`] for an answer with `ok: 0`; [`Error::Net`]; no primary found;
    /// [`Error::Stopped`] once `ctx` is done, [`Error::Deadline`] once `deadline` passed;
    /// [`Error::Closed`].
    pub fn run(
        &self,
        ctx: &Ctx,
        deadline: Option<Instant>,
        db: &str,
        cmd: &D,
        seqs: &[Sequence<'_>],
    ) -> Result<Vec<u8>, Error> {
        let mut attempt = 0;
        loop {
            let mut c = self.acquire(ctx, deadline)?;
            let r = c.run(ctx, deadline, db, cmd, seqs);
            self.release(c, r.as_ref().err());
            match r {
                Err(e) if attempt == 0 && retried(ctx, deadline, &e) => attempt = 1,
                r => return r,
            }
        }
    }

    /// Sends `ping` to the primary.
    ///
    /// # Errors
    ///
    /// As [`run`](Client::run).
    pub fn ping(&self, ctx: &Ctx, deadline: Option<Instant>) -> Result<(), Error> {
        let mut cmd = D::new();
        cmd.push("ping", 1i32);
        self.run(ctx, deadline, "admin", &cmd, &[]).map(drop)
    }

    /// Runs `cmd`, a command answered with a cursor (a `find`'s, an `aggregate`'s), on the
    /// primary, sent at most twice as [`run`](Client::run) sends it, and returns the cursor
    /// with its first batch.
    ///
    /// # Errors
    ///
    /// As [`run`](Client::run); an answer without a cursor.
    pub fn cursor(
        &self,
        ctx: &Ctx,
        deadline: Option<Instant>,
        db: &str,
        cmd: &D,
        o: CursorOptions,
    ) -> Result<Cursor, Error> {
        let mut attempt = 0;
        loop {
            let mut c = self.acquire(ctx, deadline)?;
            match c.run(ctx, deadline, db, cmd, &[]) {
                Ok(reply) => {
                    let mut cur = Cursor {
                        client: self.clone(),
                        conn: Some(c),
                        db: db.to_owned(),
                        coll: String::new(),
                        id: 0,
                        reply: Vec::new(),
                        docs: Vec::new(),
                        pos: 0,
                        pbrt: None,
                        o,
                    };
                    if let Err(e) = cur.read(reply, "firstBatch") {
                        cur.give_back(None);
                        return Err(e);
                    }
                    return Ok(cur);
                }
                Err(e) => {
                    self.release(c, Some(&e));
                    if attempt == 1 || !retried(ctx, deadline, &e) {
                        return Err(e);
                    }
                    attempt = 1;
                }
            }
        }
    }

    /// Takes a connection to the primary, waiting for one of `max_conns`.
    pub(crate) fn acquire(&self, ctx: &Ctx, deadline: Option<Instant>) -> Result<Conn, Error> {
        self.take_slot(ctx, deadline)?;
        self.conn(ctx, deadline).inspect_err(|_| self.free_slot())
    }

    /// Waits for one of `max_conns`, until `ctx` is done or `deadline` passes.
    fn take_slot(&self, ctx: &Ctx, deadline: Option<Instant>) -> Result<(), Error> {
        let inner = &self.inner;
        let mut hook: Option<Option<u64>> = None;
        let mut st = inner.lock();
        let r = loop {
            if st.closed {
                break Err(Error::Closed);
            }
            if st.used < inner.o.max_conns {
                st.used = st.used.saturating_add(1);
                break Ok(());
            }
            if ctx.is_done() {
                break Err(Error::Stopped("waiting for a connection".to_owned()));
            }
            if passed(deadline) {
                break Err(Error::Deadline("waiting for a connection".to_owned()));
            }
            if hook.is_none() {
                // The hook may run at once, here: it takes the lock.
                drop(st);
                let w: Weak<Inner> = Arc::downgrade(inner);
                hook = Some(ctx.on_cancel(move || {
                    if let Some(i) = w.upgrade() {
                        let _g = i.lock();
                        i.cv.notify_all();
                    }
                }));
                st = inner.lock();
                continue;
            }
            let left = deadline.map_or(Duration::from_secs(3600), |d| {
                d.saturating_duration_since(Instant::now())
            });
            st = inner
                .cv
                .wait_timeout(st, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        };
        drop(st);
        if let Some(Some(key)) = hook {
            ctx.forget(key);
        }
        r
    }

    fn free_slot(&self) {
        let mut st = self.inner.lock();
        st.used = st.used.saturating_sub(1);
        drop(st);
        self.inner.cv.notify_one();
    }

    /// An idle connection of the current generation, or a new one to the primary known, or to
    /// the primary found.
    fn conn(&self, ctx: &Ctx, deadline: Option<Instant>) -> Result<Conn, Error> {
        let inner = &self.inner;
        let (addr, generation) = {
            let mut st = inner.lock();
            if st.closed {
                return Err(Error::Closed);
            }
            while let Some(mut c) = st.idle.pop() {
                if c.generation == st.generation && c.err().is_none() {
                    return Ok(c);
                }
                c.close();
            }
            (st.primary.clone(), st.generation)
        };
        if !addr.is_empty() {
            let o = &inner.o;
            match Conn::dial_hello(
                &inner.net,
                inner.tls.as_ref(),
                ctx,
                deadline,
                None,
                &addr,
                o,
            ) {
                Ok(mut c) if self.is_primary(c.hello()) => {
                    match c.authenticate(ctx, deadline, None, o, Some(&inner.salts)) {
                        Ok(()) => {
                            c.generation = generation;
                            return Ok(c);
                        }
                        Err(e) => {
                            c.close();
                            if !is_net_error(&e) {
                                return Err(e);
                            }
                        }
                    }
                }
                Ok(mut c) => c.close(),
                // The call ends: the primary is not lost for it.
                Err(e @ (Error::Stopped(_) | Error::Deadline(_))) => return Err(e),
                Err(_) => {}
            }
            self.lost(generation);
        }
        self.find_primary(ctx, deadline)
    }

    /// Whether `h` is a primary this client takes.
    fn is_primary(&self, h: &Hello) -> bool {
        let rs = &self.inner.o.replica_set;
        h.is_writable_primary && (rs.is_empty() || h.set_name == *rs)
    }

    /// Forgets the primary of generation `generation`, and the idle connections to it.
    pub(crate) fn lost(&self, generation: u64) {
        let idle = {
            let mut st = self.inner.lock();
            if generation != st.generation {
                return;
            }
            st.generation = st.generation.wrapping_add(1);
            st.primary.clear();
            std::mem::take(&mut st.idle)
        };
        for mut c in idle {
            c.close();
        }
    }

    /// The current generation, advanced each time the primary is lost.
    #[cfg(test)]
    pub(crate) fn generation(&self) -> u64 {
        self.inner.lock().generation
    }

    /// The idle connections.
    #[cfg(test)]
    pub(crate) fn idle_len(&self) -> usize {
        self.inner.lock().idle.len()
    }

    /// Closes the idle connections, keeping the primary known.
    #[cfg(test)]
    pub(crate) fn drop_idle(&self) {
        let idle = std::mem::take(&mut self.inner.lock().idle);
        for mut c in idle {
            c.close();
        }
    }

    /// Asks the seeds and the members they name, in turn, until one is the primary, for at most
    /// the server selection timeout.
    fn find_primary(&self, ctx: &Ctx, deadline: Option<Instant>) -> Result<Conn, Error> {
        let inner = &self.inner;
        let o = &inner.o;
        let limit = after(o.server_selection_timeout);
        let until = earliest(limit, deadline);
        let mut errs: Vec<String> = Vec::new();
        let note = |errs: &mut Vec<String>, addr: &str, e: &dyn fmt::Display| {
            if errs.len() < MAX_ERRS {
                errs.push(format!("{addr}: {e}"));
            }
        };
        // The end of the caller's context or deadline is the caller's error; the selection
        // timeout's is not.
        let stop = |errs: &[String]| {
            let what = format!("no primary found: {}", errs.join("; "));
            if ctx.is_done() {
                Error::Stopped(what)
            } else if passed(deadline) {
                Error::Deadline(what)
            } else {
                other(format!(
                    "no primary found (within {:?}): {}",
                    o.server_selection_timeout,
                    errs.join("; ")
                ))
            }
        };
        let mut wait = FIRST_WAIT;
        loop {
            let (mut cands, generation): (VecDeque<String>, u64) = {
                let st = inner.lock();
                let c = o.hosts.iter().chain(st.known.iter()).cloned().collect();
                (c, st.generation)
            };
            let mut tried: Vec<String> = Vec::new();
            while let Some(addr) = cands.pop_front() {
                if tried.contains(&addr) {
                    continue;
                }
                tried.push(addr.clone());
                let mut c = match Conn::dial_hello(
                    &inner.net,
                    inner.tls.as_ref(),
                    ctx,
                    deadline,
                    Some(limit),
                    &addr,
                    o,
                ) {
                    Ok(c) => c,
                    Err(e) => {
                        note(&mut errs, &addr, &e);
                        if ctx.is_done() || Instant::now() >= until {
                            return Err(stop(&errs));
                        }
                        continue;
                    }
                };
                let h = c.hello().clone();
                self.learn(&h);
                if self.is_primary(&h) {
                    if let Err(e) =
                        c.authenticate(ctx, deadline, Some(limit), o, Some(&inner.salts))
                    {
                        c.close();
                        return Err(e);
                    }
                    let mut st = inner.lock();
                    if st.generation == generation {
                        st.primary.clone_from(&addr);
                    }
                    c.generation = st.generation;
                    return Ok(c);
                }
                c.close();
                if !o.replica_set.is_empty() && h.set_name != o.replica_set {
                    let why = format!("of replica set {:?}, not {:?}", h.set_name, o.replica_set);
                    note(&mut errs, &addr, &why);
                } else {
                    note(&mut errs, &addr, &"not the primary");
                }
                if !h.primary.is_empty() && !tried.contains(&h.primary) {
                    cands.push_front(h.primary.clone());
                }
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() || ctx.wait(wait.min(left)) || Instant::now() >= until {
                return Err(stop(&errs));
            }
            wait = wait.saturating_mul(2).min(LAST_WAIT);
            errs.clear();
        }
    }

    /// Keeps the members a server of the set names.
    fn learn(&self, h: &Hello) {
        let rs = &self.inner.o.replica_set;
        if h.set_name.is_empty() || !rs.is_empty() && h.set_name != *rs {
            return;
        }
        let hosts = &self.inner.o.hosts;
        let mut st = self.inner.lock();
        for m in h.hosts.iter().chain(std::iter::once(&h.primary)) {
            if !m.is_empty()
                && !hosts.contains(m)
                && !st.known.contains(m)
                && st.known.len() < MAX_KNOWN
            {
                st.known.push(m.clone());
            }
        }
    }

    /// Gives `c` back after a command whose error was `err`.
    pub(crate) fn release(&self, mut c: Conn, err: Option<&Error>) {
        if err.is_some_and(|e| is_net_error(e) || is_not_primary(e)) {
            c.close();
            self.lost(c.generation);
        } else {
            let mut st = self.inner.lock();
            if st.closed
                || c.generation != st.generation
                || c.err().is_some()
                || st.idle.len() >= self.inner.o.max_conns
            {
                drop(st);
                c.close();
            } else {
                st.idle.push(c);
            }
        }
        self.free_slot();
    }
}

/// Whether a command that failed with `e` is sent again: the primary gone, and the call not
/// ended.
fn retried(ctx: &Ctx, deadline: Option<Instant>, e: &Error) -> bool {
    !ctx.is_done() && !passed(deadline) && (is_net_error(e) || is_not_primary(e))
}

/// Reads the batches of a command's cursor, as a `find`'s or an `aggregate`'s, with `getMore`.
/// It holds its connection, one of the client's `max_conns`, until it is exhausted or closed;
/// dropped before, it closes the connection (the server's cursor is left to time out).
pub struct Cursor {
    client: Client,
    conn: Option<Conn>,
    db: String,
    coll: String,
    id: i64,
    /// The last answer, which the batch's documents are in.
    reply: Vec<u8>,
    docs: Vec<Range<usize>>,
    pos: usize,
    /// The last resume token a batch came with.
    pbrt: Option<Vec<u8>>,
    o: CursorOptions,
}

impl fmt::Debug for Cursor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cursor")
            .field("db", &self.db)
            .field("coll", &self.coll)
            .field("id", &self.id)
            .field("batch", &self.docs.len())
            .finish_non_exhaustive()
    }
}

impl Drop for Cursor {
    fn drop(&mut self) {
        if let Some(mut c) = self.conn.take() {
            c.close();
            self.client.release(c, None);
        }
    }
}

/// Where `sub` lies in `base`, when it is a part of it.
fn range_in(base: &[u8], sub: &[u8]) -> Option<Range<usize>> {
    let start = (sub.as_ptr() as usize).checked_sub(base.as_ptr() as usize)?;
    let end = start.checked_add(sub.len())?;
    (end <= base.len()).then_some(start..end)
}

impl Cursor {
    /// Takes a cursor's answer.
    fn read(&mut self, reply: Vec<u8>, field: &str) -> Result<(), Error> {
        self.reply = reply;
        self.docs.clear();
        self.pos = 0;
        let r = Raw(&self.reply);
        let doc = r
            .lookup("cursor")
            .and_then(|v| v.document())
            .ok_or_else(|| other(format!("an answer without a cursor: {r}")))?;
        let id = doc
            .lookup("id")
            .and_then(|v| v.int())
            .ok_or_else(|| other("a cursor without an id"))?;
        if let Some(ns) = doc.lookup("ns").and_then(|v| v.string_value())
            && let Some((_, coll)) = ns.split_once('.')
        {
            coll.clone_into(&mut self.coll);
        }
        self.id = id;
        let batch = doc
            .lookup(field)
            .and_then(|v| v.array())
            .unwrap_or_default();
        for d in batch {
            if d.typ != TYPE_DOCUMENT {
                return Err(other("a cursor's batch holds a non-document"));
            }
            let at = range_in(&self.reply, d.data)
                .ok_or_else(|| other("a cursor's batch outside its answer"))?;
            self.docs.push(at);
        }
        if let Some(t) = doc.lookup("postBatchResumeToken") {
            self.pbrt = t.document().map(|d| d.0.to_vec());
        }
        if id == 0 {
            self.give_back(None);
        }
        Ok(())
    }

    /// Gives the connection back.
    fn give_back(&mut self, err: Option<&Error>) {
        if let Some(c) = self.conn.take() {
            self.client.release(c, err);
        }
    }

    /// The cursor's id: 0 once the server has no more.
    #[must_use]
    pub fn id(&self) -> i64 {
        self.id
    }

    /// The current batch's documents.
    pub fn batch(&self) -> impl Iterator<Item = Raw<'_>> {
        self.docs
            .iter()
            .map(|r| Raw(self.reply.get(r.clone()).unwrap_or_default()))
    }

    /// How many documents the current batch holds.
    #[must_use]
    pub fn batch_len(&self) -> usize {
        self.docs.len()
    }

    /// A change stream's resume token after the current batch (the last one a batch came
    /// with); `None` for another cursor.
    #[must_use]
    pub fn post_batch_resume_token(&self) -> Option<Raw<'_>> {
        self.pbrt.as_deref().map(Raw)
    }

    /// Asks for the next batch with `getMore` and reports whether there was one to ask for:
    /// false once the cursor is exhausted. A batch may be empty, as a change stream's when
    /// nothing changed while it waited. A `getMore` is never sent again: one that fails ends
    /// the cursor.
    ///
    /// # Errors
    ///
    /// As [`Client::run`]; an answer without a cursor.
    pub fn next_batch(&mut self, ctx: &Ctx, deadline: Option<Instant>) -> Result<bool, Error> {
        if self.id == 0 {
            self.docs.clear();
            self.pos = 0;
            return Ok(false);
        }
        let mut cmd = D::new();
        cmd.push("getMore", self.id);
        cmd.push("collection", self.coll.as_str());
        if self.o.batch_size > 0 {
            cmd.push("batchSize", self.o.batch_size);
        }
        if !self.o.max_await.is_zero() {
            let ms = i64::try_from(self.o.max_await.as_millis()).unwrap_or(i64::MAX);
            cmd.push("maxTimeMS", ms);
        }
        let Some(c) = self.conn.as_mut() else {
            self.id = 0;
            return Err(other("a cursor without its connection"));
        };
        match c.run(ctx, deadline, &self.db, &cmd, &[]) {
            Ok(reply) => self
                .read(reply, "nextBatch")
                .map(|()| true)
                .inspect_err(|_| {
                    self.id = 0;
                    self.give_back(None);
                }),
            Err(e) => {
                self.id = 0;
                self.give_back(Some(&e));
                Err(e)
            }
        }
    }

    /// The next document, asking for batches as needed; `None` once the cursor is exhausted.
    ///
    /// # Errors
    ///
    /// As [`next_batch`](Cursor::next_batch).
    pub fn next(&mut self, ctx: &Ctx, deadline: Option<Instant>) -> Result<Option<Raw<'_>>, Error> {
        while self.pos >= self.docs.len() {
            if !self.next_batch(ctx, deadline)? {
                return Ok(None);
            }
        }
        let r = self.docs.get(self.pos).cloned().unwrap_or_default();
        self.pos = self.pos.saturating_add(1);
        Ok(Some(Raw(self.reply.get(r).unwrap_or_default())))
    }

    /// Kills the cursor on the server when it is not exhausted, and gives its connection back.
    ///
    /// # Errors
    ///
    /// `killCursors`' error.
    pub fn close(&mut self, ctx: &Ctx, deadline: Option<Instant>) -> Result<(), Error> {
        let Some(c) = self.conn.as_mut() else {
            return Ok(());
        };
        let mut r = Ok(());
        if self.id != 0 {
            let mut cmd = D::new();
            cmd.push("killCursors", self.coll.as_str());
            cmd.push("cursors", vec![Bson::Int64(self.id)]);
            r = c.run(ctx, deadline, &self.db, &cmd, &[]).map(drop);
            self.id = 0;
        }
        self.give_back(r.as_ref().err());
        r
    }
}
