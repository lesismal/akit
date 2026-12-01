//! A SQL Server for the source's queries (fit's `sync/mssql/fake_test.go`): tables of an int key
//! `id` and a value `v`, CDC's capture instances, change rows and transactions, change
//! tracking's versions; it answers the source's [`Db`] calls, not TDS.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};

use akit_sync::{Ctx, Time};

use crate::source::{Db, Dialer, ResultSet, RowFn};
use crate::values::quote_name;
use crate::wire::{Column, Param, TYPE_INTN, TYPE_NVARCHAR, Value};

/// CDC's operations.
pub(crate) const DELETE: i64 = 1;
pub(crate) const INSERT: i64 = 2;
pub(crate) const UPDATE_BEFORE: i64 = 3;
pub(crate) const UPDATE_AFTER: i64 = 4;

#[derive(Debug, Default)]
pub(crate) struct FTable {
    pub(crate) schema: String,
    pub(crate) name: String,
    pub(crate) cols: Vec<String>,
    pub(crate) pk: Vec<String>,
    pub(crate) rows: BTreeMap<i64, Vec<Value>>,
    pub(crate) ct: bool,
    /// The columns sys.columns says are cast to nvarchar, and their lengths.
    pub(crate) casts: HashMap<String, String>,
    /// The columns whose collation's code page is neither UTF-8's nor the database's.
    pub(crate) lossy: HashMap<String, String>,
    /// Change tracking's: a key's last change and version.
    pub(crate) ct_changes: BTreeMap<i64, (String, i64)>,
}

#[derive(Debug, Default)]
pub(crate) struct FInst {
    pub(crate) table: String,
    pub(crate) name: String,
    pub(crate) start: u64,
    pub(crate) created: Time,
    pub(crate) index: String,
    pub(crate) cols: Vec<String>,
    pub(crate) changes: Vec<(u64, u64, i64, Vec<Value>)>,
    /// Its start moved by a cleanup, past the row of its making.
    pub(crate) cleaned: bool,
}

#[derive(Debug, Default)]
pub(crate) struct State {
    pub(crate) cdc: bool,
    pub(crate) ct: bool,
    pub(crate) snap_iso: bool,
    pub(crate) tz: i64,
    pub(crate) tables: BTreeMap<String, FTable>,
    pub(crate) instances: Vec<FInst>,
    pub(crate) mapping: Vec<(u64, Time)>,
    /// lsn, table, command.
    pub(crate) ddls: Vec<(u64, String, String)>,
    pub(crate) max: u64,
    /// The capture instances not begun yet, one fewer each time the highest LSN is read.
    pub(crate) unstarted: i64,
    pub(crate) now: Time,
    pub(crate) ct_version: i64,
    pub(crate) min_valid: i64,
    /// Fails the queries holding a key, once each when `once`.
    pub(crate) fail: HashMap<String, String>,
    pub(crate) once: bool,
    /// Lets that many of a failing key's queries pass first.
    pub(crate) skip: HashMap<String, usize>,
    /// Answers sys.databases with no row.
    pub(crate) no_db: bool,
    pub(crate) collation: String,
    pub(crate) queries: Vec<String>,
    pub(crate) txs: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct Fake(pub(crate) Arc<Mutex<State>>);

pub(crate) fn row2(id: i64, v: &str) -> Vec<Value> {
    vec![Value::Int(id), Value::String(v.to_owned())]
}

pub(crate) fn lsn_bytes(n: u64) -> Vec<u8> {
    let mut b = vec![0u8; 2];
    b.extend_from_slice(&n.to_be_bytes());
    b
}

pub(crate) fn lsn_num(v: &Value) -> u64 {
    match v {
        Value::Bytes(b) if b.len() == 10 => {
            let mut a = [0u8; 8];
            a.copy_from_slice(&b[2..]);
            u64::from_be_bytes(a)
        }
        _ => 0,
    }
}

/// The 2026-11-10 08:00 UTC the fake's clock starts at.
pub(crate) fn start_time() -> Time {
    Time::utc(1_794_297_600, 0)
}

fn add_secs(t: Time, s: i64) -> Time {
    Time::utc(t.secs + s, t.nanos)
}

impl Fake {
    pub(crate) fn new() -> Fake {
        Fake(Arc::new(Mutex::new(State {
            cdc: true,
            snap_iso: true,
            collation: "SQL_Latin1_General_CP1_CI_AS".to_owned(),
            now: start_time(),
            ..State::default()
        })))
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Adds a table of id and v, rows 1 to n; returns its namespace.
    pub(crate) fn table(&self, name: &str, n: i64) -> String {
        let mut t = FTable {
            schema: "dbo".to_owned(),
            name: name.to_owned(),
            cols: vec!["id".to_owned(), "v".to_owned()],
            pk: vec!["id".to_owned()],
            ..FTable::default()
        };
        for i in 1..=n {
            t.rows.insert(i, row2(i, &format!("r{i}")));
        }
        let ns = format!("dbo.{name}");
        self.lock().tables.insert(ns.clone(), t);
        ns
    }

    /// Adds a capture instance of the table `ns`, starting at the next LSN.
    pub(crate) fn capture(&self, ns: &str, name: &str) -> String {
        let mut s = self.lock();
        let cols = s.tables[ns].cols.clone();
        let inst = FInst {
            table: ns.to_owned(),
            name: name.to_owned(),
            start: s.max + 1,
            created: s.now,
            cols,
            ..FInst::default()
        };
        s.now = add_secs(s.now, 1);
        s.instances.push(inst);
        name.to_owned()
    }

    pub(crate) fn inst<R>(&self, name: &str, f: impl FnOnce(&mut FInst) -> R) -> R {
        let mut s = self.lock();
        let i = s.instances.iter_mut().find(|i| i.name == name).unwrap();
        f(i)
    }

    /// Commits a transaction of changes, each of an instance: op and row.
    pub(crate) fn commit(&self, changes: &[(&str, i64, Vec<Value>)]) -> u64 {
        let mut s = self.lock();
        s.max += 1;
        let l = s.max;
        let now = s.now;
        s.mapping.push((l, now));
        s.now = add_secs(now, 1);
        for (i, (inst, op, row)) in changes.iter().enumerate() {
            let mut seq = i as u64 + 1;
            if *op == UPDATE_AFTER {
                seq -= 1;
            }
            let st = &mut *s;
            let inst = st.instances.iter_mut().find(|x| x.name == *inst).unwrap();
            inst.changes.push((l, seq, *op, row.clone()));
            let t = st.tables.get_mut(&inst.table).unwrap();
            let Value::Int(id) = row[0] else { panic!() };
            match *op {
                INSERT | UPDATE_AFTER => {
                    t.rows.insert(id, row.clone());
                }
                DELETE => {
                    t.rows.remove(&id);
                }
                _ => {}
            }
        }
        l
    }

    /// Removes a capture instance, as sys.sp_cdc_disable_table does.
    pub(crate) fn drop_inst(&self, name: &str) {
        self.lock().instances.retain(|i| i.name != name);
    }

    /// Records a change tracking change of the table's row.
    pub(crate) fn ct_change(&self, ns: &str, op: &str, row: Vec<Value>) {
        let mut s = self.lock();
        s.ct_version += 1;
        let v = s.ct_version;
        let t = s.tables.get_mut(ns).unwrap();
        let Value::Int(id) = row[0] else { panic!() };
        t.ct_changes.insert(id, (op.to_owned(), v));
        if op == "D" {
            t.rows.remove(&id);
        } else {
            t.rows.insert(id, row);
        }
    }

    pub(crate) fn fail(&self, key: &str, err: &str) {
        self.lock().fail.insert(key.to_owned(), err.to_owned());
    }

    pub(crate) fn dialer(&self) -> Dialer {
        let f = self.clone();
        Arc::new(move |_: &Ctx| {
            f.lock().failing("dial")?;
            Ok(Box::new(FakeConn(f.clone())) as Box<dyn Db>)
        })
    }
}

impl State {
    fn failing(&mut self, q: &str) -> Result<(), String> {
        let keys: Vec<String> = self.fail.keys().cloned().collect();
        for k in keys {
            if q.contains(&k) {
                if let Some(n) = self.skip.get_mut(&k) {
                    if *n > 0 {
                        *n -= 1;
                        continue;
                    }
                }
                let e = self.fail[&k].clone();
                if self.once {
                    self.fail.remove(&k);
                }
                return Err(e);
            }
        }
        Ok(())
    }
}

#[derive(Debug)]
struct FakeConn(Fake);

fn cols(names: &[String]) -> Vec<Column> {
    names
        .iter()
        .map(|n| {
            let mut c = Column::new(if n == "id" { TYPE_INTN } else { TYPE_NVARCHAR }, 0);
            c.name.clone_from(n);
            c
        })
        .collect()
}

fn names(n: &[&str]) -> Vec<String> {
    n.iter().map(|s| (*s).to_owned()).collect()
}

/// The number in `TOP (n)`, or a large one.
fn top(sql: &str) -> usize {
    sql.find("TOP (")
        .and_then(|i| {
            let rest = &sql[i + 5..];
            rest[..rest.find(')')?].parse().ok()
        })
        .unwrap_or(1 << 30)
}

/// The two bracketed names after `prefix`: `[a].[b]` as `a.b`.
fn names_after(sql: &str, prefix: &str) -> Option<String> {
    let i = sql.find(prefix)? + prefix.len();
    let rest = sql.get(i..)?.strip_prefix('[')?;
    let (a, rest) = rest.split_once("].[")?;
    let (b, _) = rest.split_once(']')?;
    Some(format!("{a}.{b}"))
}

fn named(args: &[Param], name: &str) -> Option<i64> {
    args.iter()
        .find(|p| p.name == name)
        .and_then(|p| match p.value {
            Value::Int(n) => Some(n),
            _ => None,
        })
}

fn arg_str(args: &[Param], i: usize) -> String {
    match args.get(i).map(|p| &p.value) {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn arg_lsn(args: &[Param], i: usize) -> u64 {
    args.get(i).map_or(0, |p| lsn_num(&p.value))
}

fn arg_int(args: &[Param], i: usize) -> i64 {
    match args.get(i).map(|p| &p.value) {
        Some(Value::Int(n)) => *n,
        _ => 0,
    }
}

impl State {
    fn by_from(&self, a: &str) -> Option<&FTable> {
        let ns = names_after(&format!("FROM {a}"), "FROM ")?;
        self.tables.get(&ns)
    }

    fn query(&mut self, sql: &str, args: &[Param]) -> Result<ResultSet, String> {
        self.queries.push(sql.to_owned());
        self.failing(sql)?;
        let top = top(sql);
        let none = Vec::new();
        if sql.starts_with("SELECT is_cdc_enabled") {
            if self.no_db {
                return Ok((none, Vec::new()));
            }
            let iso = i64::from(self.snap_iso);
            return Ok((
                none,
                vec![vec![
                    Value::Bool(self.cdc),
                    Value::Int(iso),
                    Value::Int(self.tz),
                    Value::String(self.collation.clone()),
                ]],
            ));
        }
        if sql.contains("sys.change_tracking_databases") {
            let rows = if self.ct {
                vec![vec![Value::Int(1)]]
            } else {
                Vec::new()
            };
            return Ok((none, rows));
        }
        if sql.contains("FROM cdc.change_tables ct JOIN") {
            let rows = self
                .instances
                .iter()
                .map(|i| {
                    let t = &self.tables[&i.table];
                    vec![
                        Value::String(t.schema.clone()),
                        Value::String(t.name.clone()),
                        Value::String(i.name.clone()),
                        Value::Bytes(lsn_bytes(i.start)),
                        Value::DateTime(i.created),
                        if i.index.is_empty() {
                            Value::Null
                        } else {
                            Value::String(i.index.clone())
                        },
                    ]
                })
                .collect();
            return Ok((none, rows));
        }
        if sql.starts_with("SELECT capture_instance") {
            let rows = self
                .instances
                .iter()
                .map(|i| vec![Value::String(i.name.clone())])
                .collect();
            return Ok((none, rows));
        }
        if sql.contains("cdc.captured_columns") {
            let a = arg_str(args, 0);
            for i in &self.instances {
                if a == format!("cdc.{}", quote_name(&format!("{}_CT", i.name))) {
                    let t = &self.tables[&i.table];
                    let rows = i
                        .cols
                        .iter()
                        .map(|c| {
                            vec![
                                Value::String(c.clone()),
                                t.casts
                                    .get(c)
                                    .map_or(Value::Null, |n| Value::String(n.clone())),
                                t.lossy
                                    .get(c)
                                    .map_or(Value::Null, |n| Value::String(n.clone())),
                            ]
                        })
                        .collect();
                    return Ok((none, rows));
                }
            }
            return Ok((none, Vec::new()));
        }
        if sql.contains("sys.change_tracking_tables") {
            let rows = self
                .tables
                .values()
                .filter(|t| t.ct)
                .map(|t| {
                    vec![
                        Value::String(t.schema.clone()),
                        Value::String(t.name.clone()),
                    ]
                })
                .collect();
            return Ok((none, rows));
        }
        if sql.contains("FROM sys.columns WHERE") {
            let rows = self.by_from(&arg_str(args, 0)).map_or(Vec::new(), |t| {
                t.cols
                    .iter()
                    .map(|c| {
                        vec![
                            Value::String(c.clone()),
                            t.casts
                                .get(c)
                                .map_or(Value::Null, |n| Value::String(n.clone())),
                        ]
                    })
                    .collect()
            });
            return Ok((none, rows));
        }
        if sql.contains("FROM sys.indexes") {
            let rows = if sql.contains("is_primary_key") {
                self.by_from(&arg_str(args, 0)).map_or(Vec::new(), |t| {
                    t.pk.iter()
                        .map(|k| vec![Value::String(k.clone())])
                        .collect()
                })
            } else {
                vec![vec![Value::String("id".to_owned())]]
            };
            return Ok((none, rows));
        }
        if sql.contains("FROM sys.partitions") {
            let n = self
                .by_from(&arg_str(args, 0))
                .map_or(0, |t| t.rows.len() as i64);
            return Ok((none, vec![vec![Value::Int(n)]]));
        }
        if sql.contains("sys.fn_cdc_get_max_lsn()") {
            let max = if self.max > 0 {
                Value::Bytes(lsn_bytes(self.max))
            } else {
                Value::Null
            };
            let unstarted = self.unstarted;
            self.unstarted = (self.unstarted - 1).max(0);
            return Ok((
                none,
                vec![vec![
                    max,
                    Value::DateTime(self.now),
                    Value::Int(unstarted),
                    Value::Int(self.instances.len() as i64),
                ]],
            ));
        }
        if sql.starts_with("SELECT CHANGE_TRACKING_CURRENT_VERSION()") {
            return Ok((
                none,
                vec![vec![Value::Int(self.ct_version), Value::DateTime(self.now)]],
            ));
        }
        if sql.starts_with("SELECT CHANGE_TRACKING_MIN_VALID_VERSION") {
            return Ok((none, vec![vec![Value::Int(self.min_valid)]]));
        }
        if sql.contains("sys.fn_cdc_get_min_lsn") {
            let rows = self
                .instances
                .iter()
                .map(|i| {
                    vec![
                        Value::String(i.name.clone()),
                        Value::Bytes(lsn_bytes(i.start)),
                    ]
                })
                .collect();
            return Ok((none, rows));
        }
        if sql.starts_with("SELECT tran_end_time FROM cdc.lsn_time_mapping") {
            // An instance not cleaned up starts at the row of its making.
            let at = arg_lsn(args, 0);
            let made = self
                .instances
                .iter()
                .find(|i| i.start == at && !i.cleaned)
                .map(|i| i.created);
            let v = made
                .or_else(|| self.mapping.iter().find(|(l, _)| *l == at).map(|(_, t)| *t))
                .map_or(Value::Null, Value::DateTime);
            return Ok((none, vec![vec![v]]));
        }
        if sql.contains("FROM cdc.lsn_time_mapping WHERE") {
            let (lo, hi) = (arg_lsn(args, 0), arg_lsn(args, 1));
            let rows: Vec<Vec<Value>> = self
                .mapping
                .iter()
                .filter(|(l, _)| *l > lo && *l <= hi)
                .take(top)
                .map(|(l, at)| vec![Value::Bytes(lsn_bytes(*l)), Value::DateTime(*at)])
                .collect();
            if sql.starts_with("SELECT COUNT_BIG(*)") {
                return Ok((none, vec![vec![Value::Int(rows.len() as i64)]]));
            }
            return Ok((none, rows));
        }
        if sql.contains("fn_cdc_get_all_changes_") {
            return self.changes(sql, top, args);
        }
        if sql.contains("cdc.ddl_history") {
            let (lo, hi) = (arg_lsn(args, 0), arg_lsn(args, 1));
            let rows = self
                .ddls
                .iter()
                .filter(|(l, _, _)| *l > lo && *l <= hi)
                .map(|(l, t, cmd)| {
                    vec![
                        Value::Bytes(lsn_bytes(*l)),
                        Value::DateTime(self.now),
                        Value::String(cmd.clone()),
                        Value::String("dbo".to_owned()),
                        Value::String(t.clone()),
                    ]
                })
                .collect();
            return Ok((none, rows));
        }
        if sql.contains("CHANGETABLE") {
            return self.ct_changes(sql, top, args);
        }
        if sql.starts_with("SELECT ") {
            return self.snapshot(sql, top, args);
        }
        Err(format!("fake: no answer to {sql:?}"))
    }

    fn snapshot(&self, sql: &str, top: usize, args: &[Param]) -> Result<ResultSet, String> {
        let ns = names_after(sql, "FROM ").ok_or_else(|| format!("fake: no table in {sql:?}"))?;
        let t = self
            .tables
            .get(&ns)
            .ok_or("fake: error 208, invalid object name")?;
        let after = named(args, "@k1").unwrap_or(i64::MIN);
        let lo = named(args, "@l1").unwrap_or(i64::MIN);
        let hi = named(args, "@h1").unwrap_or(i64::MAX);
        let ids = t
            .rows
            .keys()
            .copied()
            .filter(|&id| id > after && id >= lo && id < hi);
        if let Some(i) = sql.find(" OFFSET ") {
            // A chunk's bound: the key `n` rows on.
            let n: usize = sql[i + 8..].split(' ').next().unwrap().parse().unwrap();
            let rows = ids.skip(n).take(1).map(|id| vec![Value::Int(id)]).collect();
            return Ok((cols(&names(&["id"])), rows));
        }
        let rows = ids.take(top).map(|id| t.rows[&id].clone()).collect();
        Ok((cols(&t.cols), rows))
    }

    fn changes(&self, sql: &str, top: usize, args: &[Param]) -> Result<ResultSet, String> {
        let i = sql.find("[fn_cdc_get_all_changes_").unwrap() + 24;
        let name = &sql[i..i + sql[i..].find(']').unwrap()];
        let Some(inst) = self.instances.iter().find(|x| x.name == name) else {
            return Err("fake: error 208, invalid object name".to_owned());
        };
        let (lo, hi) = (arg_lsn(args, 0), arg_lsn(args, 1));
        if lo < inst.start {
            return Err("fake: error 313, the LSN is out of the instance's range".to_owned());
        }
        let seq = if args.len() > 2 { arg_lsn(args, 2) } else { 0 };
        let mut rows = Vec::new();
        let (mut last_lsn, mut last_seq) = (0, 0);
        for (l, s, op, row) in &inst.changes {
            if *l < lo || *l > hi || (*s <= seq && args.len() > 2) {
                continue;
            }
            if rows.len() >= top && (*l != last_lsn || *s != last_seq) {
                break;
            }
            let mut r = vec![
                Value::Bytes(lsn_bytes(*l)),
                Value::Bytes(lsn_bytes(*s)),
                Value::Int(*op),
            ];
            r.extend(row.iter().cloned());
            rows.push(r);
            (last_lsn, last_seq) = (*l, *s);
        }
        let mut n = names(&["__$start_lsn", "__$seqval", "__$operation"]);
        n.extend(inst.cols.iter().cloned());
        Ok((cols(&n), rows))
    }

    fn ct_changes(&self, sql: &str, top: usize, args: &[Param]) -> Result<ResultSet, String> {
        let ns = names_after(sql, "CHANGES ").unwrap();
        let t = &self.tables[&ns];
        let (v, cur) = (arg_int(args, 0), arg_int(args, 1));
        let after = named(args, "@k1").unwrap_or(i64::MIN);
        let mut rows = Vec::new();
        for (id, (op, cv)) in &t.ct_changes {
            if *cv > v && *cv <= cur && *id > after {
                if rows.len() >= top {
                    break;
                }
                let mut r = vec![Value::String(op.clone()), Value::Int(*id)];
                match t.rows.get(id) {
                    Some(row) => r.extend(row.iter().cloned()),
                    None => r.extend(t.cols.iter().map(|_| Value::Null)),
                }
                rows.push(r);
            }
        }
        let mut n = names(&["SYS_CHANGE_OPERATION", "id"]);
        n.extend(t.cols.iter().cloned());
        Ok((cols(&n), rows))
    }
}

impl Db for FakeConn {
    fn query_all(&mut self, _: &Ctx, sql: &str, args: &[Param]) -> Result<ResultSet, String> {
        self.0.lock().query(sql, args)
    }

    fn each(
        &mut self,
        ctx: &Ctx,
        sql: &str,
        args: &[Param],
        f: &mut RowFn<'_>,
    ) -> Result<(), String> {
        let (cols, rows) = self.query_all(ctx, sql, args)?;
        for r in rows {
            f(&cols, r)?;
        }
        Ok(())
    }

    fn begin(&mut self, _: &Ctx, isolation: &str) -> Result<(), String> {
        let mut s = self.0.lock();
        s.txs.push(format!("begin {isolation}"));
        s.failing("BEGIN")
    }

    fn commit(&mut self, _: &Ctx) -> Result<(), String> {
        let mut s = self.0.lock();
        s.txs.push("commit".to_owned());
        s.failing("COMMIT")
    }

    fn rollback(&mut self, _: &Ctx) {
        self.0.lock().txs.push("rollback".to_owned());
    }
}
