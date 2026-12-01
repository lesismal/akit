//! The source `http` (fit's `httpsync.Source`): the bodies a route's `sync_ingest` handler
//! offers it ([`Intake::offer`]), read into records on the pipeline's source thread, each
//! request answered once every sink has acknowledged its records ([`Source::acknowledged`]).

use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use akit_config::sync::{HttpForm, HttpFraming, HttpSource as Params, JsonForm};
use akit_sync::{Codec, Ctx, JsonCodec, Record, Registry, Run, Source, Stopped, Time, Tx};

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What a request is answered (fit's `Outcome`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// 200 once every sink has its records, 400 for a body that is not what the source reads,
    /// or 503 when they may not be written.
    pub status: u16,
    /// How many records the body held, with 200.
    pub records: usize,
    /// Why, with a status other than 200.
    pub error: String,
}

impl Outcome {
    pub(crate) fn of(status: u16, error: impl Into<String>) -> Outcome {
        Outcome {
            status,
            records: 0,
            error: error.into(),
        }
    }
}

/// What a request's answer is handed to, once: on the pipeline's threads, or the caller's.
pub type Answer = Box<dyn FnOnce(Outcome) + Send>;

/// Why [`Intake::offer`] refused a body (fit's `ErrBusy` and `ErrMediaType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The source's pending requests or bytes are full, or it is not running: the client tries
    /// again later (503).
    Busy,
    /// The body's `Content-Type` is not one the source reads (415).
    MediaType,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Refused::Busy => "the pipeline is busy: try again",
            Refused::MediaType => "the Content-Type is not one the pipeline reads",
        })
    }
}

/// A body offered to the source.
struct Request {
    body: Vec<u8>,
    answer: Answer,
    at: Time,
}

/// A request whose records were emitted, until they are acknowledged.
struct Waiting {
    seq: u64,
    records: usize,
    answer: Answer,
}

#[derive(Default)]
struct State {
    /// The source's run reads the inbox.
    running: bool,
    /// The run's `Ctx` is done: wakes its wait.
    stop: bool,
    inbox: VecDeque<Request>,
    /// The requests taken and not yet answered for good, and their bodies' bytes not yet read.
    count: usize,
    bytes: u64,
    /// The requests whose records were emitted, in order, until acknowledged.
    waiting: VecDeque<Waiting>,
    run_id: String,
    seq: u64,
}

/// The side of the source the handler offers bodies to: its bounds, its queue and the requests
/// it answers.
pub struct Intake {
    codec: Option<Arc<dyn Codec>>,
    framing: HttpFraming,
    json: JsonCodec,
    namespace: String,
    max_requests: usize,
    max_bytes: u64,
    st: Mutex<State>,
    cv: Condvar,
}

impl fmt::Debug for Intake {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Intake")
            .field("namespace", &self.namespace)
            .field("max_requests", &self.max_requests)
            .field("max_bytes", &self.max_bytes)
            .finish_non_exhaustive()
    }
}

/// Whether a `Content-Type` is one JSON is read from (fit's `jsonType`): none, JSON, NDJSON,
/// JSON lines, `text/plain` or a `+json` type, its parameters aside.
#[must_use]
pub fn json_type(ct: &str) -> bool {
    if ct.trim().is_empty() {
        return true;
    }
    let mut parts = ct.split(';');
    let mt = parts.next().unwrap_or_default().trim().to_ascii_lowercase();
    // Go's mime.ParseMediaType: a type/subtype of tokens, each parameter a name=value.
    let token = |s: &str| akit_config::sync::valid_token(s);
    let Some((t, sub)) = mt.split_once('/') else {
        return false;
    };
    if !token(t) || !token(sub) {
        return false;
    }
    for p in parts {
        let p = p.trim();
        if p.is_empty() {
            continue;
        }
        match p.split_once('=') {
            Some((k, v)) if token(k.trim()) && !v.trim().is_empty() => {}
            _ => return false,
        }
    }
    matches!(
        mt.as_str(),
        "application/json"
            | "application/x-ndjson"
            | "application/ndjson"
            | "application/jsonl"
            | "application/x-jsonlines"
            | "text/plain"
    ) || (t == "application" && sub.ends_with("+json"))
}

impl Intake {
    fn st(&self) -> MutexGuard<'_, State> {
        lock(&self.st)
    }

    /// Hands the source a request's body, which it reads into records on the pipeline's source
    /// thread; `answer` is called once, from a thread of the pipeline's or the caller's, with
    /// the outcome. It never waits: when the source has no room, or does not run, it refuses
    /// the body and hands `answer` back, uncalled.
    ///
    /// # Errors
    ///
    /// [`Refused::MediaType`] for a `Content-Type` that is not JSON's without a codec,
    /// [`Refused::Busy`] when the pending requests or bytes are full or the source does not
    /// run; with `answer`.
    pub fn offer(
        &self,
        body: Vec<u8>,
        content_type: &str,
        answer: Answer,
    ) -> Result<(), (Refused, Answer)> {
        if self.codec.is_none() && !json_type(content_type) {
            return Err((Refused::MediaType, answer));
        }
        let len = u64::try_from(body.len()).unwrap_or(u64::MAX);
        {
            let mut st = self.st();
            if !st.running
                || st.count >= self.max_requests
                || (st.bytes > 0 && st.bytes.saturating_add(len) > self.max_bytes)
            {
                return Err((Refused::Busy, answer));
            }
            st.inbox.push_back(Request {
                body,
                answer,
                at: Time::now(),
            });
            st.count = st.count.saturating_add(1);
            st.bytes = st.bytes.saturating_add(len);
        }
        self.cv.notify_all();
        Ok(())
    }

    /// Answers a request, once, and lets its room go.
    fn finish(&self, answer: Answer, o: Outcome) {
        {
            let mut st = self.st();
            st.count = st.count.saturating_sub(1);
        }
        answer(o);
    }

    /// The requests taken and not yet answered for good, and the bytes of their bodies not yet
    /// read: for the tests.
    #[must_use]
    pub fn pending(&self) -> (usize, u64) {
        let st = self.st();
        (st.count, st.bytes)
    }

    /// Whether its run reads bodies now.
    #[must_use]
    pub fn running(&self) -> bool {
        self.st().running
    }

    /// Reads `body` into records, all or none (fit's `decode`).
    pub(crate) fn decode(&self, body: &[u8]) -> Result<Vec<Record>, String> {
        let mut recs = Vec::new();
        let mut emit = |r: Record| recs.push(r);
        if let Some(c) = &self.codec {
            if self.framing == HttpFraming::Body {
                c.decode(body, &mut emit)?;
                return Ok(recs);
            }
            for (i, line) in body.split(|&b| b == b'\n').enumerate() {
                let line = line.strip_suffix(b"\r").unwrap_or(line);
                if line.is_empty() {
                    continue;
                }
                c.decode(line, &mut emit)
                    .map_err(|e| format!("line {}: {e}", i.saturating_add(1)))?;
            }
            return Ok(recs);
        }
        let mut i = 0;
        let mut n = 0usize;
        while let Some((start, end)) =
            next_value(body, &mut i).map_err(|e| format!("value {}: {e}", n.saturating_add(1)))?
        {
            n = n.saturating_add(1);
            let raw = body.get(start..end).unwrap_or_default();
            if raw.first() == Some(&b'[') {
                let elems = elements(raw).map_err(|e| format!("value {n}: {e}"))?;
                for (k, (s, e)) in elems.into_iter().enumerate() {
                    self.json
                        .decode(raw.get(s..e).unwrap_or_default(), &mut emit)
                        .map_err(|err| {
                            format!("value {n}, element {}: {err}", k.saturating_add(1))
                        })?;
                }
                continue;
            }
            self.json
                .decode(raw, &mut emit)
                .map_err(|e| format!("value {n}: {e}"))?;
        }
        Ok(recs)
    }
}

// ---- A sequence of JSON values, as Go's `json.Decoder` reads one: the values' extents, which
// the codec then parses (and checks) one by one.

fn ws(b: &[u8], i: &mut usize) {
    while b
        .get(*i)
        .is_some_and(|c| matches!(c, b' ' | b'\t' | b'\r' | b'\n'))
    {
        *i = i.saturating_add(1);
    }
}

/// The end of the JSON value at `i` (its first byte not white space).
fn value_end(b: &[u8], i: usize) -> Result<usize, String> {
    const EOF: &str = "unexpected end of JSON input";
    let Some(&c) = b.get(i) else {
        return Err(EOF.into());
    };
    match c {
        b'"' | b'{' | b'[' => {
            let mut depth = 0usize;
            let mut j = i;
            let mut in_str = false;
            while let Some(&c) = b.get(j) {
                j = j.saturating_add(1);
                if in_str {
                    match c {
                        b'\\' => j = j.saturating_add(1),
                        b'"' => {
                            in_str = false;
                            if depth == 0 {
                                return Ok(j);
                            }
                        }
                        _ => {}
                    }
                    continue;
                }
                match c {
                    b'"' => in_str = true,
                    b'{' | b'[' => depth = depth.saturating_add(1),
                    b'}' | b']' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            return Ok(j);
                        }
                    }
                    _ => {}
                }
            }
            Err(EOF.into())
        }
        b'}' | b']' | b',' | b':' => Err(format!(
            "invalid character {:?} looking for beginning of value",
            char::from(c)
        )),
        _ => {
            let mut j = i;
            while b.get(j).is_some_and(|c| {
                !matches!(
                    c,
                    b' ' | b'\t' | b'\r' | b'\n' | b',' | b']' | b'}' | b'[' | b'{' | b'"' | b':'
                )
            }) {
                j = j.saturating_add(1);
            }
            Ok(j)
        }
    }
}

/// The next value of the sequence from `i`, `None` at its end.
fn next_value(b: &[u8], i: &mut usize) -> Result<Option<(usize, usize)>, String> {
    ws(b, i);
    if *i >= b.len() {
        return Ok(None);
    }
    let start = *i;
    let end = value_end(b, start)?;
    *i = end;
    Ok(Some((start, end)))
}

/// The elements of the array `raw`, by their extents in it.
pub(crate) fn elements(raw: &[u8]) -> Result<Vec<(usize, usize)>, String> {
    let inner_end = raw.len().saturating_sub(1);
    if raw.last() != Some(&b']') {
        return Err("the array is not closed".into());
    }
    let mut out = Vec::new();
    let mut i = 1;
    ws(raw, &mut i);
    if i == inner_end {
        return Ok(out);
    }
    loop {
        ws(raw, &mut i);
        if i >= inner_end {
            return Err("invalid character ']' looking for beginning of value".into());
        }
        let start = i;
        let end = value_end(raw, start)?;
        if end > inner_end {
            return Err("unexpected end of JSON input".into());
        }
        out.push((start, end));
        i = end;
        ws(raw, &mut i);
        match raw.get(i) {
            Some(b',') if i < inner_end => i = i.saturating_add(1),
            _ if i == inner_end => return Ok(out),
            Some(&c) => {
                return Err(format!(
                    "invalid character {:?} after array element",
                    char::from(c)
                ));
            }
            None => return Err("unexpected end of JSON input".into()),
        }
    }
}

// ---- The running sources, by pipeline (fit's registry): a slot each pipeline's name has, which
// the handler takes once, when its route is compiled, and its source fills while it runs.

/// Where the `http` source of a pipeline is while it runs.
#[derive(Debug, Default)]
pub struct Slot {
    cur: Mutex<Option<Arc<Intake>>>,
    cv: Condvar,
}

impl Slot {
    /// The source running in the pipeline, `None` when none is.
    #[must_use]
    pub fn current(&self) -> Option<Arc<Intake>> {
        lock(&self.cur).clone()
    }

    /// Waits until a source runs in the pipeline, `timeout` at most, and returns it.
    #[must_use]
    pub fn wait(&self, timeout: Duration) -> Option<Arc<Intake>> {
        if self.wait_until(timeout, |c| c.is_some()) {
            self.current()
        } else {
            None
        }
    }

    /// Waits until `cond` holds of the source running in the pipeline (`None` for none),
    /// `timeout` at most, and reports whether it does: for the tests.
    pub fn wait_until(
        &self,
        timeout: Duration,
        cond: impl Fn(Option<&Arc<Intake>>) -> bool,
    ) -> bool {
        let until = Instant::now().checked_add(timeout);
        let mut g = lock(&self.cur);
        loop {
            if cond(g.as_ref()) {
                return true;
            }
            let left = until.map_or(Duration::from_secs(3600), |u| {
                u.saturating_duration_since(Instant::now())
            });
            if left.is_zero() {
                return false;
            }
            g = self
                .cv
                .wait_timeout(g, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Makes `it` the pipeline's source; the one it replaces stops taking bodies before the
    /// slot's lock is let go, so that no one finds `it` here while the old one still takes them.
    /// The slot's lock is taken before an intake's, never after.
    fn set(&self, it: &Arc<Intake>) -> Option<Arc<Intake>> {
        let mut cur = lock(&self.cur);
        let old = cur.replace(Arc::clone(it));
        if let Some(o) = old.as_ref().filter(|o| !Arc::ptr_eq(o, it)) {
            o.st().running = false;
        }
        drop(cur);
        self.cv.notify_all();
        old
    }

    fn clear(&self, it: &Arc<Intake>) {
        let mut cur = lock(&self.cur);
        if cur.as_ref().is_some_and(|c| Arc::ptr_eq(c, it)) {
            *cur = None;
        }
        drop(cur);
        self.cv.notify_all();
    }
}

static SLOTS: Mutex<BTreeMap<String, Weak<Slot>>> = Mutex::new(BTreeMap::new());

/// The slot of the pipeline `name`, made when no one holds it.
#[must_use]
pub fn slot(name: &str) -> Arc<Slot> {
    let mut m = lock(&SLOTS);
    if let Some(s) = m.get(name).and_then(Weak::upgrade) {
        return s;
    }
    m.retain(|_, w| w.strong_count() > 0);
    let s = Arc::new(Slot::default());
    m.insert(name.to_owned(), Arc::downgrade(&s));
    s
}

/// The `http` source running in the pipeline `name`, `None` when none is (fit's `Lookup`).
#[must_use]
pub fn lookup(name: &str) -> Option<Arc<Intake>> {
    let s = lock(&SLOTS).get(name).and_then(Weak::upgrade)?;
    s.current()
}

/// The source `http`.
pub struct HttpSource {
    intake: Arc<Intake>,
}

impl fmt::Debug for HttpSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpSource")
            .field("intake", &self.intake)
            .finish()
    }
}

/// The source's position: a run of it and the request's number within it, as fit's
/// `json.Marshal` writes it. It is not resumed from.
fn position(run: &str, seq: u64) -> String {
    format!(r#"{{"run":"{run}","request":{seq}}}"#)
}

/// The run and the request of a position of the source's; `None` for any other.
fn parse_position(p: &str) -> Option<(&str, u64)> {
    let rest = p.trim().strip_prefix(r#"{"run":""#)?;
    let (run, rest) = rest.split_once('"')?;
    let n = rest.strip_prefix(r#","request":"#)?.strip_suffix('}')?;
    Some((run, n.parse().ok()?))
}

/// A new run's ID: 12 hex digits of randomness.
fn run_id() -> String {
    let mut b = [0u8; 6];
    let _ = akio_crypto::rand::fill_random(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl HttpSource {
    /// The source of `p`, its codec made by `reg`.
    ///
    /// # Errors
    ///
    /// A codec that does not load.
    pub fn new(p: &Params, reg: &Registry) -> Result<HttpSource, String> {
        let codec = match &p.codec {
            Some(c) => Some(reg.codec_of(Some(c)).map_err(|e| format!("codec: {e}"))?),
            None => None,
        };
        let form = match p.form {
            HttpForm::Plain => JsonForm::Plain,
            HttpForm::Record => JsonForm::Record,
        };
        Ok(HttpSource {
            intake: Arc::new(Intake {
                codec,
                framing: p.framing,
                json: JsonCodec::new(form),
                namespace: p.namespace().to_owned(),
                max_requests: p.max_pending_requests(),
                max_bytes: p.max_pending_bytes(),
                st: Mutex::new(State::default()),
                cv: Condvar::new(),
            }),
        })
    }

    /// Where the handler offers it bodies.
    #[must_use]
    pub fn intake(&self) -> &Arc<Intake> {
        &self.intake
    }

    /// Reads `q` into records and emits them, the last carrying the position its answer waits
    /// for (fit's `take`).
    fn take(&self, q: Request, run: &Run<'_>) -> Result<(), String> {
        let it = &self.intake;
        let recs = it.decode(&q.body);
        {
            let mut st = it.st();
            let len = u64::try_from(q.body.len()).unwrap_or(u64::MAX);
            st.bytes = st.bytes.saturating_sub(len);
        }
        drop(q.body);
        let recs = match recs {
            Err(e) => {
                it.finish(q.answer, Outcome::of(400, e));
                return Ok(());
            }
            Ok(r) if r.is_empty() => {
                it.finish(q.answer, Outcome::of(200, ""));
                return Ok(());
            }
            Ok(r) => r,
        };
        let n = recs.len();
        let (seq, pos, id) = {
            let mut st = it.st();
            st.seq = st.seq.saturating_add(1);
            let seq = st.seq;
            st.waiting.push_back(Waiting {
                seq,
                records: n,
                answer: q.answer,
            });
            (seq, position(&st.run_id, seq), st.run_id.clone())
        };
        let tx = if n > 1 {
            format!("http-{id}-{seq}")
        } else {
            String::new()
        };
        for (i, mut rec) in recs.into_iter().enumerate() {
            "http".clone_into(&mut rec.source);
            if rec.namespace.is_empty() {
                rec.namespace.clone_from(&it.namespace);
            }
            if rec.commit_time.is_none() {
                rec.commit_time = Some(q.at);
            }
            let last = i.saturating_add(1) == n;
            rec.tx = Tx {
                id: tx.clone(),
                first: !tx.is_empty() && i == 0,
                last: !tx.is_empty() && last,
            };
            rec.position = last.then(|| pos.clone());
            if run.emit(rec).is_err() {
                self.drop_waiting(seq, "the pipeline is stopping");
                return Err(Stopped.to_string());
            }
        }
        Ok(())
    }

    /// Takes request `seq` out of the waiting, if it is there, and answers it 503.
    fn drop_waiting(&self, seq: u64, why: &str) {
        let w = {
            let mut st = self.intake.st();
            let i = st.waiting.iter().position(|w| w.seq == seq);
            i.and_then(|i| st.waiting.remove(i))
        };
        if let Some(w) = w {
            self.intake.finish(w.answer, Outcome::of(503, why));
        }
    }
}

impl Source for HttpSource {
    /// Passes at once (fit's `Source.Test`, I195b): it reaches nothing, its clients reach akit;
    /// whether it takes requests is the pipeline's state, not a connection.
    fn connection_test(&self, _ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(Ok(Vec::new()))
    }

    /// Registers the source under its pipeline, and reads the bodies offered to it into records
    /// until `ctx` is done. It never ends by itself, in a job (mode `once`) too.
    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        let it = &self.intake;
        let stale: Vec<Waiting> = {
            let mut st = it.st();
            st.run_id = run_id();
            st.running = true;
            st.stop = false;
            st.waiting.drain(..).collect()
        };
        // What an earlier run emitted and was not acknowledged is gone with it.
        for w in stale {
            it.finish(w.answer, Outcome::of(503, "the pipeline restarted"));
        }
        let slot = slot(run.pipeline);
        // The source it replaces stops taking bodies as the slot changes (`Slot::set`).
        let _ = slot.set(it);
        let wake = Arc::downgrade(it);
        let hook = ctx.on_cancel(move || {
            if let Some(it) = wake.upgrade() {
                it.st().stop = true;
                it.cv.notify_all();
            }
        });
        let res = loop {
            let q = {
                let mut st = it.st();
                loop {
                    if st.stop || ctx.is_done() {
                        break None;
                    }
                    if let Some(q) = st.inbox.pop_front() {
                        break Some(q);
                    }
                    st = it.cv.wait(st).unwrap_or_else(PoisonError::into_inner);
                }
            };
            let Some(q) = q else {
                break Err(Stopped.to_string());
            };
            if let Err(e) = self.take(q, run) {
                break Err(e);
            }
        };
        if let Some(k) = hook {
            ctx.forget(k);
        }
        let left: Vec<Request> = {
            let mut st = it.st();
            st.running = false;
            st.bytes = 0;
            st.inbox.drain(..).collect()
        };
        // Cleared after `running` is false: the clear wakes whoever waits on the slot for this
        // run's end (`Slot::wait_until`), and a waiter woken before it changed would sleep on.
        slot.clear(it);
        for q in left {
            it.finish(q.answer, Outcome::of(503, "the pipeline is stopping"));
        }
        res
    }

    /// Answers 200 every request whose records every sink has.
    fn acknowledged(&self, position: &str) {
        let Some((run, at)) = parse_position(position) else {
            return;
        };
        let done: Vec<Waiting> = {
            let mut st = self.intake.st();
            if run != st.run_id {
                return;
            }
            let n = st.waiting.iter().take_while(|w| w.seq <= at).count();
            st.waiting.drain(..n).collect()
        };
        for w in done {
            let records = w.records;
            self.intake.finish(
                w.answer,
                Outcome {
                    status: 200,
                    records,
                    error: String::new(),
                },
            );
        }
    }
}

impl Drop for HttpSource {
    /// Answers 503 what is still waiting for its records' acknowledgement (fit's `Cleanup`).
    fn drop(&mut self) {
        let w: Vec<Waiting> = self.intake.st().waiting.drain(..).collect();
        for w in w {
            self.intake
                .finish(w.answer, Outcome::of(503, "the pipeline stopped"));
        }
    }
}

#[cfg(test)]
pub(crate) fn test_intake(max_requests: usize, max_bytes: u64) -> Intake {
    Intake {
        codec: None,
        framing: HttpFraming::Lines,
        json: JsonCodec::new(JsonForm::Plain),
        namespace: "http".into(),
        max_requests,
        max_bytes,
        st: Mutex::new(State {
            running: true,
            ..State::default()
        }),
        cv: Condvar::new(),
    }
}

#[cfg(test)]
pub(crate) fn parse_pos(p: &str) -> Option<(String, u64)> {
    parse_position(p).map(|(r, n)| (r.to_owned(), n))
}
