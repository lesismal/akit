//! The source `tidb` (fit's `synctidb.Source`, `source.go` and `snapshot.go`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use akit_config::sync::TidbSource as Conf;
use akit_config::value::{Value as J, parse};
use akit_sync::cdc::{
    CanalJsonCodec, SimpleColumn, SimpleTable, TicdcSimpleCodec, load_zone, tso_time,
};
use akit_sync::json::append_string;
use akit_sync::{Codec, Ctx, Op, Record, Registry, Run, Source, SourceLag, Stopped, Tx, Value};
use akit_sync_kafka::KafkaSource;
use akit_sync_mysql::conn::{process_env, wire_config};
use akit_sync_net::Net;

use crate::snapshot::{Arg, Db, MAX_PAGE_BYTES, Table, WireDb, key_of, quote, schema, value};

/// What reads the changes: the kafka source, or the tests' fake.
pub(crate) trait Stream: Send + Sync {
    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String>;
    fn test(&self, ctx: &Ctx) -> Result<(), String>;
}

impl Stream for KafkaSource {
    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        Source::run(self, ctx, run)
    }

    fn test(&self, ctx: &Ctx) -> Result<(), String> {
        KafkaSource::test(self, ctx)
    }
}

/// Dials a connection to TiDB.
pub(crate) type Dial = dyn Fn(&Ctx) -> Result<Box<dyn Db>, String> + Send + Sync;

/// The source `tidb`.
pub struct TidbSource {
    conf: Conf,
    dial: Box<Dial>,
    stream: Arc<dyn Stream>,
    /// The simple protocol's codec, given the tables' schemas; `None` for canal-json.
    simple: Option<Arc<TicdcSimpleCodec>>,
    keep: BTreeSet<String>,
    /// The tables' schemas the source read, for canal-json's `ENUM` and `SET` labels.
    schemas: Mutex<BTreeMap<String, Arc<Table>>>,
}

impl std::fmt::Debug for TidbSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TidbSource")
            .field("tables", &self.conf.tables)
            .finish_non_exhaustive()
    }
}

/// The source's position (fit's `position`): the snapshot's timestamp, and where the snapshot
/// is, or, once it is done, the kafka source's position.
#[derive(Debug, Clone, Default, PartialEq)]
struct Position {
    ts: u64,
    snapshot: Option<SnapPos>,
    kafka: Option<String>,
}

/// Where the snapshot is: the index in `tables` of the table being read, and the key of the
/// last row read of it, in its canonical JSON.
#[derive(Debug, Clone, Default, PartialEq)]
struct SnapPos {
    table: usize,
    after: Option<String>,
}

impl Position {
    /// The position as Go's `json.Marshal` writes fit's struct: `ts` and `kafka` left out when
    /// empty.
    fn to_json(&self) -> String {
        let mut b = String::from("{");
        if self.ts != 0 {
            b.push_str("\"ts\":");
            b.push_str(&self.ts.to_string());
        }
        if let Some(s) = &self.snapshot {
            if b.len() > 1 {
                b.push(',');
            }
            b.push_str("\"snapshot\":{\"table\":");
            b.push_str(&s.table.to_string());
            if let Some(a) = &s.after {
                b.push_str(",\"after\":");
                b.push_str(a);
            }
            b.push('}');
        }
        if let Some(k) = &self.kafka {
            if b.len() > 1 {
                b.push(',');
            }
            b.push_str("\"kafka\":");
            b.push_str(k);
        }
        b.push('}');
        b
    }

    /// Reads a position as Go's `json.Unmarshal` reads fit's struct (member names in any case).
    fn read(from: &str) -> Result<Position, String> {
        let bad = |e: &str| format!("tidb: the checkpoint {from}: {e}");
        let top = match parse(from).map_err(|e| bad(&e.to_string()))? {
            J::Object(m) => m,
            J::Null => Vec::new(),
            _ => return Err(bad("not an object")),
        };
        let mut p = Position::default();
        for (k, v) in top {
            if k.eq_ignore_ascii_case("ts") {
                p.ts = match v {
                    J::Null => 0,
                    J::Number(n) => n.parse().map_err(|_| bad("ts is not a TiDB timestamp"))?,
                    _ => return Err(bad("ts is not a number")),
                };
            } else if k.eq_ignore_ascii_case("snapshot") {
                p.snapshot = match v {
                    J::Null => None,
                    J::Object(m) => {
                        let mut s = SnapPos::default();
                        for (k, v) in m {
                            if k.eq_ignore_ascii_case("table") {
                                s.table = match v {
                                    J::Null => 0,
                                    J::Number(n) => n.parse().map_err(|_| {
                                        bad("snapshot.table is not a table's index")
                                    })?,
                                    _ => return Err(bad("snapshot.table is not a number")),
                                };
                            } else if k.eq_ignore_ascii_case("after") {
                                s.after = Some(compact(&v));
                            }
                        }
                        Some(s)
                    }
                    _ => return Err(bad("snapshot is not an object")),
                };
            } else if k.eq_ignore_ascii_case("kafka") {
                p.kafka = match v {
                    J::Null => None,
                    v => Some(compact(&v)),
                };
            }
        }
        Ok(p)
    }
}

/// `v` as compact JSON, as Go's `json.Marshal` writes a raw message (its strings' `<`, `>` and
/// `&` escaped).
fn compact(v: &J) -> String {
    fn write(b: &mut String, v: &J) {
        match v {
            J::Null => b.push_str("null"),
            J::Bool(x) => b.push_str(if *x { "true" } else { "false" }),
            J::Number(n) => b.push_str(n),
            J::String(s) => append_string(b, s),
            J::Array(a) => {
                b.push('[');
                for (i, e) in a.iter().enumerate() {
                    if i > 0 {
                        b.push(',');
                    }
                    write(b, e);
                }
                b.push(']');
            }
            J::Object(m) => {
                b.push('{');
                for (i, (k, e)) in m.iter().enumerate() {
                    if i > 0 {
                        b.push(',');
                    }
                    append_string(b, k);
                    b.push(':');
                    write(b, e);
                }
                b.push('}');
            }
        }
    }
    let mut b = String::new();
    write(&mut b, v);
    b
}

impl TidbSource {
    /// The source of `c`, its connections on `reg`'s engine (or one of their own).
    ///
    /// # Errors
    ///
    /// A zone that does not load, a connection param the MySQL client or the kafka source
    /// refuses (the password's variable unset, a TLS file that cannot be read).
    pub fn new(c: &Conf, reg: &Registry) -> Result<TidbSource, String> {
        let zone = load_zone(&c.time_zone).map_err(|e| format!("tidb: time_zone: {e}"))?;
        let simple = c
            .simple()
            .then(|| Arc::new(TicdcSimpleCodec::new(zone.clone())));
        let codec: Arc<dyn Codec> = match &simple {
            Some(s) => s.clone(),
            None => Arc::new(CanalJsonCodec::new(zone)),
        };
        let stream = akit_sync_kafka::source_with_codec(&c.kafka, reg, codec)?.keep_single_tx();
        let mut cfg =
            wire_config(&c.conn(), &process_env).map_err(|e| e.replacen("mysql: ", "tidb: ", 1))?;
        cfg.timeout = c.timeout();
        let net = Net::of(reg)?;
        let dial = move |ctx: &Ctx| -> Result<Box<dyn Db>, String> {
            Ok(Box::new(WireDb::dial(&net, &cfg, ctx)?))
        };
        Ok(TidbSource::with(
            c,
            Box::new(dial),
            Arc::new(stream),
            simple,
        ))
    }

    pub(crate) fn with(
        c: &Conf,
        dial: Box<Dial>,
        stream: Arc<dyn Stream>,
        simple: Option<Arc<TicdcSimpleCodec>>,
    ) -> TidbSource {
        TidbSource {
            conf: c.clone(),
            dial,
            stream,
            simple,
            keep: c.tables.iter().cloned().collect(),
            schemas: Mutex::new(BTreeMap::new()),
        }
    }

    /// The simple protocol's codec, when the source reads that protocol.
    #[must_use]
    pub fn simple_codec(&self) -> Option<&Arc<TicdcSimpleCodec>> {
        self.simple.as_ref()
    }

    /// Logs in to TiDB and runs `SELECT 1`, then tests Kafka as the kafka source does.
    ///
    /// # Errors
    ///
    /// TiDB's or Kafka's.
    pub fn test(&self, ctx: &Ctx) -> Result<(), String> {
        let mut c = (self.dial)(ctx)?;
        let r = c.exec("SELECT 1", &[]);
        c.close();
        r?;
        self.stream.test(ctx)
    }

    /// Keeps a table's schema, as reading it does: for the tests.
    #[cfg(test)]
    pub(crate) fn schemas_insert(&self, ns: &str, t: Table) {
        self.schemas().insert(ns.to_owned(), Arc::new(t));
    }

    fn schemas(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, Arc<Table>>> {
        self.schemas.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reads a table's schema, and keeps it for the labels.
    fn schema_of(&self, c: &mut dyn Db, ns: &str) -> Result<Arc<Table>, String> {
        let t = Arc::new(schema(c, ns)?);
        self.schemas().insert(ns.to_owned(), t.clone());
        Ok(t)
    }

    /// Reads the tables' schemas (fit's `seed`): for canal-json's `ENUM` and `SET` labels, and
    /// for the simple codec's rows that come before the changefeed's next bootstrap.
    fn seed(&self, c: &mut dyn Db) -> Result<(), String> {
        for ns in &self.conf.tables {
            let t = self.schema_of(c, ns)?;
            if let Some(simple) = &self.simple {
                simple.set_table(
                    ns,
                    SimpleTable {
                        key: Some(t.key.clone()),
                        columns: t
                            .cols
                            .iter()
                            .map(|col| SimpleColumn {
                                name: col.name.clone(),
                                typ: col.typ.clone(),
                                elements: col.elements.clone().unwrap_or_default(),
                            })
                            .collect(),
                    },
                );
            }
        }
        Ok(())
    }

    /// Reads the tables at one timestamp, taken now or the checkpoint's, in pages by primary
    /// key, from where `p` says (fit's `snapshot`). A timestamp taken now, none of the tables
    /// read, is the pipeline's checkpoint before the first record: a run killed before the next
    /// reads the snapshot again at it, and the changes after it, rather than at a later one,
    /// after which the changes between the two would be left out.
    fn snapshot(&self, c: &mut dyn Db, p: &mut Position, run: &Run<'_>) -> Result<(), String> {
        c.exec("SET time_zone = '+00:00'", &[])
            .map_err(|e| format!("tidb: {e}"))?;
        if p.ts == 0 {
            p.ts = current_ts(c)?;
            run.save_start(&p.to_json())?;
        }
        c.exec(&format!("SET @@tidb_snapshot = '{}'", p.ts), &[])
            .map_err(|e| {
                format!(
                    "tidb: reading at {} (older than the GC safe point?): {e}",
                    p.ts
                )
            })?;
        let start = p.snapshot.as_ref().map_or(0, |s| s.table);
        for i in start..self.conf.tables.len() {
            let mut after = Value::Null;
            if i == start {
                if let Some(a) = p.snapshot.as_ref().and_then(|s| s.after.as_deref()) {
                    after = Value::from_json(a)
                        .map_err(|e| format!("tidb: the checkpoint's key: {e}"))?;
                }
            }
            self.read_table(c, i, p.ts, after, run)?;
        }
        p.snapshot = None;
        Ok(())
    }

    /// Reads table `i` after the key `after`, page by page (fit's `readTable`).
    fn read_table(
        &self,
        c: &mut dyn Db,
        i: usize,
        ts: u64,
        mut after: Value,
        run: &Run<'_>,
    ) -> Result<(), String> {
        let Some(ns) = self.conf.tables.get(i) else {
            return Ok(());
        };
        let t = self.schema_of(c, ns)?;
        if t.key.is_empty() {
            return Err(format!("tidb: {ns} has no primary key"));
        }
        let names: Vec<String> = t.cols.iter().map(|c| quote(&c.name)).collect();
        let keys: Vec<String> = t.key.iter().map(|k| quote(k)).collect();
        let marks = vec!["?"; t.key.len()].join(", ");
        let from = format!("{}.{}", quote(&t.db), quote(&t.name));
        let page_rows = self.conf.page_rows();
        let order = format!(" ORDER BY {} LIMIT {page_rows}", keys.join(", "));
        let commit = tso_time(ts);
        loop {
            let mut q = format!("SELECT {} FROM {from}", names.join(", "));
            let mut args = Vec::new();
            if !after.is_null() {
                q.push_str(&format!(" WHERE ({}) > ({marks})", keys.join(", ")));
                for k in &t.key {
                    args.push(Arg::of(after.get(k).unwrap_or(&Value::Null)));
                }
            }
            q.push_str(&order);
            let page = c
                .query(&q, &args, MAX_PAGE_BYTES)
                .map_err(|e| format!("tidb: reading {ns}: {e}"))?;
            let n = page.rows.len();
            for vals in page.rows {
                let row = Value::Map(
                    t.cols
                        .iter()
                        .zip(
                            vals.into_iter()
                                .chain(std::iter::repeat(crate::snapshot::Cell::Null)),
                        )
                        .map(|(col, v)| akit_sync::Field::new(col.name.clone(), value(col, v)))
                        .collect(),
                );
                let key = key_of(&row, &t.key);
                let pos = Position {
                    ts,
                    snapshot: Some(SnapPos {
                        table: i,
                        after: Some(key.to_json()?),
                    }),
                    kafka: None,
                };
                let mut rec = Record::default();
                crate::NAME.clone_into(&mut rec.source);
                rec.namespace.clone_from(ns);
                rec.op = Some(Op::Insert);
                rec.key = key.clone();
                rec.after = row;
                rec.commit_time = Some(commit);
                rec.position = Some(pos.to_json());
                run.emit(rec).map_err(|e| e.to_string())?;
                after = key;
            }
            if n < page_rows && !page.cut {
                return Ok(());
            }
            if n == 0 {
                return Err(format!("tidb: reading {ns}: a page of no rows cut short"));
            }
        }
    }

    /// Whether a change is one the source hands on (fit's `keep`): of a table it keeps,
    /// committed after the snapshot.
    fn keep(&self, rec: &Record, ts: u64) -> bool {
        if !self.keep.is_empty() && !self.keep.contains(&rec.namespace) {
            return false;
        }
        if ts > 0 {
            if let Ok(cts) = rec.tx.id.parse::<u64>() {
                if cts <= ts {
                    return false;
                }
            }
        }
        true
    }

    /// canal-json's `ENUM` and `SET` numbers made their labels, by the schemas the source read,
    /// so that a change's row is the snapshot's (fit's `labels`).
    fn labels(&self, rec: &mut Record) {
        if self.simple.is_some() {
            return;
        }
        let Some(t) = self.schemas().get(&rec.namespace).cloned() else {
            return;
        };
        let fix = |row: &mut Value| {
            let Value::Map(fields) = row else {
                return;
            };
            for f in fields.iter_mut() {
                let Value::String(s) = &f.value else {
                    continue;
                };
                for col in &t.cols {
                    let Some(elements) = col.elements.as_ref().filter(|_| col.name == f.name)
                    else {
                        continue;
                    };
                    let Some(n) = akit_sync::cdc::go_parse_uint(s) else {
                        break;
                    };
                    let label = if col.typ.base == "enum" {
                        usize::try_from(n)
                            .ok()
                            .filter(|&n| n > 0)
                            .and_then(|n| elements.get(n.saturating_sub(1)))
                            .cloned()
                            .unwrap_or_default()
                    } else {
                        elements
                            .iter()
                            .take(64)
                            .enumerate()
                            .filter(|(b, _)| n & (1u64 << b) != 0)
                            .map(|(_, e)| e.as_str())
                            .collect::<Vec<_>>()
                            .join(",")
                    };
                    f.value = Value::String(label);
                    break;
                }
            }
        };
        fix(&mut rec.before);
        fix(&mut rec.after);
    }

    /// Runs the kafka source from its position, the records of other tables, and those
    /// committed at or before `ts`, left out (fit's `changes`). A record left out with a
    /// position hands it on as a position-only record, so that a checkpoint follows the topic
    /// through changes of other tables.
    fn changes(
        &self,
        ctx: &Ctx,
        run: &Run<'_>,
        ts: u64,
        from: Option<String>,
    ) -> Result<(), String> {
        let emit = |mut rec: Record| -> Result<(), Stopped> {
            if let Some(kp) = rec.position.take() {
                rec.position = Some(
                    Position {
                        ts,
                        snapshot: None,
                        kafka: Some(kp),
                    }
                    .to_json(),
                );
            }
            let keep = self.keep(&rec, ts);
            // A message of one record keeps its codec's transaction for keep; it goes on as
            // fit's does, without one.
            if rec.tx.first && rec.tx.last {
                rec.tx = Tx::default();
            }
            if !keep {
                // A message's records are all of one table and commit, kept or left out
                // together: its position, on the last, moves the checkpoint past them.
                return match rec.position {
                    Some(p) => run.emit_position(|| p),
                    None => Ok(()),
                };
            }
            self.labels(&mut rec);
            crate::NAME.clone_into(&mut rec.source);
            run.emit(rec)
        };
        let lag = |l: SourceLag| run.report_lag(l.behind, &l.unit);
        let inner = Run::new(from, run.once, run.pipeline, &emit).with_lag(&lag);
        self.stream.run(ctx, &inner)
    }
}

/// The timestamp a transaction started now reads at (fit's `currentTS`).
fn current_ts(c: &mut dyn Db) -> Result<u64, String> {
    c.exec("BEGIN", &[]).map_err(|e| format!("tidb: {e}"))?;
    let rs = c.query(
        "SELECT @@tidb_current_ts",
        &[],
        crate::snapshot::MAX_SCHEMA_BYTES,
    );
    let _ = c.exec("ROLLBACK", &[]);
    let rs = rs.map_err(|e| format!("tidb: the current timestamp: {e}"))?;
    let cell = match rs.rows.as_slice() {
        [row] if row.len() == 1 => row
            .first()
            .map(crate::snapshot::Cell::text)
            .unwrap_or_default(),
        rows => {
            return Err(format!("tidb: the current timestamp: {} rows", rows.len()));
        }
    };
    match cell.parse::<u64>() {
        Ok(ts) if ts > 0 => Ok(ts),
        _ => Err(format!(
            "tidb: the current timestamp {cell:?}: is the server TiDB?"
        )),
    }
}

impl Source for TidbSource {
    fn connection_test(&self, ctx: &Ctx) -> Option<Result<Vec<String>, String>> {
        Some(self.test(ctx).map(|()| Vec::new()))
    }

    fn run(&self, ctx: &Ctx, run: &Run<'_>) -> Result<(), String> {
        let mut p = match &run.from {
            Some(f) => Position::read(f)?,
            None if self.conf.snapshot() != "never" => Position {
                snapshot: Some(SnapPos::default()),
                ..Position::default()
            },
            None => Position::default(),
        };
        if !self.conf.tables.is_empty() {
            let mut c = (self.dial)(ctx).map_err(|e| format!("tidb: {e}"))?;
            let mut r = self.seed(&mut *c);
            if r.is_ok() && p.snapshot.is_some() {
                r = self.snapshot(&mut *c, &mut p, run);
            }
            c.close();
            r?;
        }
        self.changes(ctx, run, p.ts, p.kafka)
    }
}

/// The client's config, for the tests.
#[cfg(test)]
pub(crate) fn wire_cfg(c: &Conf) -> Result<akit_sync_mysql::wire::Config, String> {
    let mut cfg = wire_config(&c.conn(), &process_env)?;
    cfg.timeout = c.timeout();
    Ok(cfg)
}
