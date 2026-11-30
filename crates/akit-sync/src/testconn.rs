//! The connectors for tests and trials (fit's `sync/testconn.go`): the source `generate` makes
//! records, split in chunks for a job with `chunk_records` (I174), the sink `memory` keeps them,
//! taking parallel writes, the sink `stdout` prints them.

use std::collections::BTreeMap;
use std::io::Write;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::connector::{
    Chunk, Chunker, Ctx, MAX_CHUNKS, Run, Sink, Source, Stopped, WriteError, lock,
};
use crate::record::{Op, Record, Tx};
use crate::value::{Date, Field, Time, Value};

/// The source `generate`: numbered records of every value type, the same ones each time, in
/// transactions of `tx_size`. Its position is the count of records made, `{"n":<count>}`.
#[derive(Debug, Clone, Default)]
pub struct Generate {
    /// How many records to make; 0 makes them without end.
    pub records: u64,
    /// How many records a transaction holds; 0 or 1 makes each its own.
    pub tx_size: u64,
    /// The records' namespace; `generate.records` when empty.
    pub namespace: String,
    /// How long to wait after each transaction; none when zero.
    pub interval: Duration,
    /// In a job, the records split into chunks of this many, by ranges of their ids, each
    /// record a transaction of its own (I174); not split when 0.
    pub chunk_records: u64,
}

impl Generate {
    /// The source of `g`, the config's params.
    #[must_use]
    pub fn of(g: &akit_config::sync::Generate) -> Generate {
        Generate {
            records: g.records,
            tx_size: u64::try_from(g.tx_size).unwrap_or(1),
            namespace: g.namespace.clone(),
            interval: g.interval,
            chunk_records: g.chunk_records,
        }
    }
}

impl Chunker for Generate {
    /// `chunk_records`' chunks, none without it (fit's `Generate.Chunks`).
    fn chunks(&self, _ctx: &Ctx) -> Result<Vec<Chunk>, String> {
        if self.chunk_records == 0 || self.records == 0 {
            return Ok(Vec::new());
        }
        let n = self.records.div_ceil(self.chunk_records);
        if n > u64::try_from(MAX_CHUNKS).unwrap_or(u64::MAX) {
            return Err(format!(
                "generate: {} records in chunks of {} are more than {MAX_CHUNKS} chunks",
                self.records, self.chunk_records
            ));
        }
        let mut plan = Vec::new();
        let mut lo = 0u64;
        while lo < self.records {
            let hi = lo.saturating_add(self.chunk_records).min(self.records);
            plan.push(Chunk {
                namespace: self.namespace.clone(),
                lo: Some(lo.to_string()),
                hi: Some(hi.to_string()),
                rows: i64::try_from(hi.saturating_sub(lo)).unwrap_or(i64::MAX),
            });
            lo = hi;
        }
        Ok(plan)
    }

    /// Makes the records of `chunk`, from its `lo`, or `from`'s count, to before its `hi`.
    fn read_chunk(
        &self,
        ctx: &Ctx,
        chunk: &Chunk,
        from: Option<&str>,
        emit: &mut dyn FnMut(Record) -> Result<(), Stopped>,
    ) -> Result<(), String> {
        let bound = |b: &Option<String>| b.as_deref().and_then(|s| s.parse::<u64>().ok());
        let (Some(mut lo), Some(hi)) = (bound(&chunk.lo), bound(&chunk.hi)) else {
            return Err(format!(
                "generate: the chunk {}-{}: not counts",
                chunk.lo.as_deref().unwrap_or("null"),
                chunk.hi.as_deref().unwrap_or("null")
            ));
        };
        if let Some(p) = from {
            lo = position_n(p)?;
        }
        while lo < hi {
            emit(generate_record(&self.namespace, lo, self.records, 1))
                .map_err(|e| e.to_string())?;
            if !self.interval.is_zero() && !ctx.sleep(self.interval) {
                return Err("context canceled".into());
            }
            lo = lo.saturating_add(1);
        }
        Ok(())
    }
}

fn byte(n: u64) -> u8 {
    u8::try_from(n & 0xff).unwrap_or(0)
}

/// The record `generate` makes at `n`, counting from 0, of `total` (0 for no end), in
/// transactions of `tx_size` (fit's `GenerateRecord`).
#[must_use]
// `tx_size` is at least 1, `n % 365` small, `total - 1` taken when `total > 0`.
#[allow(clippy::arithmetic_side_effects)]
pub fn generate_record(namespace: &str, n: u64, total: u64, tx_size: u64) -> Record {
    let namespace = if namespace.is_empty() {
        "generate.records"
    } else {
        namespace
    };
    let tx_size = tx_size.max(1);
    let id = i64::try_from(n).unwrap_or(i64::MAX);
    let key = Value::Map(vec![Field::new("id", Value::Int(id))]);
    let secs = 1_700_000_000i64.saturating_add(id);
    let row = Value::Map(vec![
        Field::new("id", Value::Int(id)),
        Field::new("name", Value::String(format!("record-{n}"))),
        Field::new("count", Value::Uint(n.wrapping_mul(3))),
        Field::new("score", Value::Float(n as f64 / 4.0)),
        Field::new("price", Value::Decimal(format!("{n}.{:02}", n % 100))),
        Field::new("even", Value::Bool(n % 2 == 0)),
        Field::new("blob", Value::Bytes(vec![byte(n), byte(n >> 8), 0xff])),
        Field::new(
            "at",
            Value::Time(Time::utc(
                secs,
                u32::try_from(n % 1000)
                    .unwrap_or(0)
                    .saturating_mul(1_000_000),
            )),
        ),
        Field::new(
            "day",
            Value::Date(Date::new(2026, 1, 1 + u32::try_from(n % 365).unwrap_or(0))),
        ),
        Field::new("doc", Value::Json(format!("{{\"n\":{n}}}"))),
        Field::new(
            "tags",
            Value::Array(vec![Value::String("a".into()), Value::Int(id % 10)]),
        ),
        Field::new("none", Value::Null),
    ]);
    let mut r = Record {
        source: "generate".into(),
        namespace: namespace.to_owned(),
        key: key.clone(),
        commit_time: Some(Time::utc(secs, 0)),
        position: Some(format!("{{\"n\":{}}}", n.saturating_add(1))),
        ..Record::default()
    };
    match n % 7 {
        5 => {
            r.op = Some(Op::Update);
            r.before = key;
            r.after = row;
        }
        6 => {
            r.op = Some(Op::Delete);
            r.before = row;
        }
        _ => {
            r.op = Some(Op::Insert);
            r.after = row;
        }
    }
    if tx_size > 1 {
        r.tx = Tx {
            id: format!("tx-{}", n / tx_size),
            first: n % tx_size == 0,
            last: n % tx_size == tx_size - 1 || (total > 0 && n == total - 1),
        };
    }
    r
}

/// The count a `generate` position holds, `{"n":<count>}`, read as Go's `json.Unmarshal` reads it
/// into fit's struct: the name in any case, 0 when it has none.
fn position_n(p: &str) -> Result<u64, String> {
    use akit_config::value::{Value as J, parse};
    let bad = |why: &str| format!("generate: the checkpoint {p}: {why}");
    let J::Object(ms) = parse(p).map_err(|e| bad(&e.to_string()))? else {
        return Err(bad("not an object"));
    };
    let mut n = 0;
    for (k, v) in ms {
        if k.eq_ignore_ascii_case("n") {
            n = match v {
                J::Number(s) => s.parse::<u64>().map_err(|_| bad("not a count"))?,
                J::Null => 0,
                _ => return Err(bad("not a count")),
            };
        }
    }
    Ok(n)
}

impl Source for Generate {
    /// Passes at once: generate reads nothing from anywhere (fit's `Test`, I195).
    fn connection_test(&self, _ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(Ok(Vec::new()))
    }

    fn chunker(&self) -> Option<&dyn Chunker> {
        Some(self)
    }

    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        let mut n = match &run.from {
            Some(p) => position_n(p)?,
            None => 0,
        };
        let tx = self.tx_size.max(1);
        while self.records == 0 || n < self.records {
            let rec = generate_record(&self.namespace, n, self.records, tx);
            let boundary = rec.boundary();
            run.emit(rec).map_err(|e| e.to_string())?;
            if !self.interval.is_zero() && boundary && !ctx.sleep(self.interval) {
                return Err("context canceled".into());
            }
            n = n.saturating_add(1);
        }
        Ok(())
    }
}

/// A memory sink's store hook, for tests: called with each batch before it is kept; an error
/// is the write's, and one naming a record keeps the records before it.
pub type MemHook = Arc<dyn Fn(&Ctx, &[Arc<Record>]) -> Result<(), WriteError> + Send + Sync>;

#[derive(Default)]
struct MemInner {
    recs: Vec<Arc<Record>>,
    hook: Option<MemHook>,
}

/// A `memory` sink's store: the records written, in order.
#[derive(Default)]
pub struct MemStore {
    m: Mutex<MemInner>,
    cv: Condvar,
}

impl std::fmt::Debug for MemStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemStore")
            .field("records", &lock(&self.m).recs.len())
            .finish()
    }
}

fn stores() -> &'static Mutex<BTreeMap<String, Arc<MemStore>>> {
    static STORES: OnceLock<Mutex<BTreeMap<String, Arc<MemStore>>>> = OnceLock::new();
    STORES.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// The store named `name` (`default` when empty), made when there is none.
#[must_use]
pub fn memory_store(name: &str) -> Arc<MemStore> {
    let name = if name.is_empty() { "default" } else { name };
    Arc::clone(lock(stores()).entry(name.to_owned()).or_default())
}

impl MemStore {
    /// Has the store call `hook` with each batch before keeping it; `None` removes it.
    pub fn set_hook(&self, hook: Option<MemHook>) {
        lock(&self.m).hook = hook;
    }

    /// The records kept, in the order written.
    #[must_use]
    pub fn records(&self) -> Vec<Arc<Record>> {
        lock(&self.m).recs.clone()
    }

    /// How many records are kept.
    #[must_use]
    pub fn len(&self) -> usize {
        lock(&self.m).recs.len()
    }

    /// Whether none is.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Empties the store and removes its hook.
    pub fn reset(&self) {
        let mut g = lock(&self.m);
        g.recs.clear();
        g.hook = None;
    }

    /// Waits until the store holds at least `n` records, `timeout` at most, and reports
    /// whether it does.
    #[must_use]
    pub fn wait_len(&self, n: usize, timeout: Duration) -> bool {
        let until = Instant::now().checked_add(timeout);
        let mut g = lock(&self.m);
        while g.recs.len() < n {
            let left = until.map_or(Duration::from_secs(3600), |u| {
                u.saturating_duration_since(Instant::now())
            });
            if left.is_zero() {
                return false;
            }
            g = self
                .cv
                .wait_timeout(g, left)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
        true
    }

    fn write(&self, ctx: &Ctx, batch: &[Arc<Record>], most: usize) -> Result<(), WriteError> {
        let most = if most == 0 {
            akit_config::sync::DEFAULT_MEMORY_RECORDS
        } else {
            most
        };
        let hook = lock(&self.m).hook.clone();
        let mut keep = batch;
        let mut err = None;
        if let Some(h) = hook {
            if let Err(e) = h(ctx, batch) {
                // An index past the batch says, as the runtime takes it, that none was written.
                keep = match e.index {
                    Some(i) if i < batch.len() => batch.get(..i).unwrap_or_default(),
                    _ => &[],
                };
                err = Some(e);
            }
        }
        let mut g = lock(&self.m);
        let room = most.saturating_sub(g.recs.len());
        let res = if keep.len() > room {
            g.recs.extend(keep.iter().take(room).cloned());
            Err(WriteError::at(
                room,
                format!("the memory store is full: {most} records"),
            ))
        } else {
            g.recs.extend(keep.iter().cloned());
            err.map_or(Ok(()), Err)
        };
        drop(g);
        self.cv.notify_all();
        res
    }
}

/// The sink `memory`: keeps the records written in a store named by `store`, up to
/// `max_records`.
#[derive(Debug)]
pub struct Memory {
    store: Arc<MemStore>,
    max_records: usize,
}

impl Memory {
    /// The sink of `m`, the config's params.
    #[must_use]
    pub fn of(m: &akit_config::sync::Memory) -> Memory {
        Memory {
            store: memory_store(&m.store),
            max_records: m.max_records,
        }
    }
}

impl Sink for Memory {
    /// Passes at once: the store is in memory (fit's `Test`, I195).
    fn connection_test(&self, _ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(Ok(Vec::new()))
    }

    fn write(&self, ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        self.store.write(ctx, batch, self.max_records)
    }

    /// The store has a lock: a job may write with several writers (fit's `ParallelWrites`).
    fn parallel_writes(&self) -> bool {
        true
    }
}

/// Where `stdout` writes; standard output when `None`. Tests replace it.
type Out = Box<dyn Write + Send>;

fn out() -> &'static Mutex<Option<Out>> {
    static OUT: OnceLock<Mutex<Option<Out>>> = OnceLock::new();
    OUT.get_or_init(|| Mutex::new(None))
}

/// Has the sink `stdout` write to `w` (standard output when `None`), for tests.
pub fn set_stdout(w: Option<Box<dyn Write + Send>>) {
    *lock(out()) = w;
}

/// The sink `stdout`: each record as a line of its canonical JSON on standard output.
#[derive(Debug, Default)]
pub struct Stdout;

impl Sink for Stdout {
    /// Passes at once: standard output is always there (fit's `Test`, I195).
    fn connection_test(&self, _ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(Ok(Vec::new()))
    }

    fn write(&self, _ctx: &Ctx, batch: &[Arc<Record>]) -> Result<(), WriteError> {
        let mut buf = String::new();
        for r in batch {
            r.append_json(&mut buf).map_err(WriteError::whole)?;
            buf.push('\n');
        }
        let mut g = lock(out());
        let res = match g.as_mut() {
            Some(w) => w.write_all(buf.as_bytes()).and_then(|()| w.flush()),
            None => {
                let mut o = std::io::stdout().lock();
                o.write_all(buf.as_bytes()).and_then(|()| o.flush())
            }
        };
        res.map_err(|e| WriteError::whole(e.to_string()))
    }
}

#[cfg(test)]
mod tests;
