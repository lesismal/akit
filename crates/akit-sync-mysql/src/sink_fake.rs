//! The sink's tests' server (fit's `fake_test.go`, its `fakeDB`): a server's tables in memory,
//! with transactions: what a transaction writes is seen only once it commits, and a connection
//! closed rolls it back. A statement is all or nothing, as InnoDB's are.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::type_complexity,
    unreachable_pub
)]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};

use akit_sync::Ctx;

use crate::sink::{Dial, SinkConn};
use crate::wire::{Error, Param, ServerError};

/// A table's rows by key, each a row's values by column, as text.
type Table = BTreeMap<String, BTreeMap<String, String>>;
type Tables = HashMap<String, Table>;

/// Asked before each statement (and `"dial"`) with its arguments: an error it returns is the
/// statement's, and a [`Error::Broken`] one breaks the connection.
pub(crate) type FailFn = Arc<dyn Fn(&str, &[String]) -> Option<Error> + Send + Sync>;

/// One connection's state.
#[derive(Default)]
struct ConnState {
    work: Option<Tables>,
    /// The keys the transaction wrote, by table, which its commit writes to the committed rows,
    /// so that connections' commits do not undo one another's.
    touched: HashMap<String, BTreeSet<String>>,
    broken: Option<Error>,
    closed: bool,
}

#[derive(Default)]
pub(crate) struct Db {
    /// Each table's key columns.
    pub keys: HashMap<String, Vec<String>>,
    data: Tables,
    pub version: String,
    pub fail: Option<FailFn>,
    pub stmts: Vec<String>,
    pub dials: usize,
    conns: Vec<ConnState>,
}

/// The fake server, shared by its connections.
#[derive(Clone)]
pub(crate) struct Fake(Arc<Mutex<Db>>);

/// A broken connection's error, as the client gives it.
pub(crate) fn broken() -> Error {
    Error::Broken(Box::new(Error::Io("fake: connection broken".to_owned())))
}

/// A server's error.
pub(crate) fn server(code: u16, state: &str, msg: &str) -> Error {
    Error::Server(ServerError {
        code,
        state: state.to_owned(),
        message: msg.to_owned(),
    })
}

fn syntax(q: &str) -> Error {
    server(1064, "42000", &format!("fake: {q}"))
}

/// A parameter as the fake keeps it.
fn text(p: &Param<'_>) -> String {
    match p {
        Param::Null => "NULL".to_owned(),
        Param::Bool(b) => u8::from(*b).to_string(),
        Param::Int(n) => n.to_string(),
        Param::Uint(n) => n.to_string(),
        Param::Float(f) => f.to_string(),
        Param::Double(f) => f.to_string(),
        Param::Str(s) => (*s).to_owned(),
        Param::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
        Param::DateTime(d) => format!("{d:?}"),
        Param::SystemTime(t) => format!("{t:?}"),
        Param::Time(t) => t.to_string(),
    }
}

/// `db`.`t` as db.t.
fn unquote_table(s: &str) -> String {
    s.replace('`', "")
}

/// `(`a`,`b`)` or `a` as its columns.
fn unquote_cols(s: &str) -> Vec<String> {
    s.trim_matches(|c| c == '(' || c == ')')
        .split(',')
        .map(|c| c.trim().trim_matches('`').to_owned())
        .collect()
}

impl Fake {
    /// A server whose tables have `keys`.
    pub(crate) fn new(keys: &[(&str, &[&str])]) -> Fake {
        let db = Db {
            keys: keys
                .iter()
                .map(|(t, k)| ((*t).to_owned(), k.iter().map(|c| (*c).to_owned()).collect()))
                .collect(),
            version: "8.4.3".to_owned(),
            ..Db::default()
        };
        Fake(Arc::new(Mutex::new(db)))
    }

    pub(crate) fn db(&self) -> MutexGuard<'_, Db> {
        self.0.lock().unwrap()
    }

    /// Sets the hook asked before each statement.
    pub(crate) fn fail(
        &self,
        f: impl Fn(&str, &[String]) -> Option<Error> + Send + Sync + 'static,
    ) {
        self.db().fail = Some(Arc::new(f));
    }

    pub(crate) fn no_fail(&self) {
        self.db().fail = None;
    }

    /// The dialler of the sink's connections to it.
    pub(crate) fn dial(&self) -> Dial {
        let f = self.clone();
        Arc::new(move |_: &Ctx| {
            let mut d = f.db();
            d.dials += 1;
            if let Some(fail) = d.fail.clone() {
                if let Some(e) = fail("dial", &[]) {
                    return Err(e);
                }
            }
            d.conns.push(ConnState::default());
            let id = d.conns.len() - 1;
            let version = d.version.clone();
            Ok(Box::new(FakeConn {
                f: f.clone(),
                id,
                version,
            }) as Box<dyn SinkConn>)
        })
    }

    /// A table's committed rows, each as k=v,... sorted by column, the rows sorted.
    pub(crate) fn rows(&self, table: &str) -> Vec<String> {
        let d = self.db();
        let mut out: Vec<String> = d
            .data
            .get(table)
            .map(|t| {
                t.values()
                    .map(|r| {
                        r.iter()
                            .map(|(k, v)| format!("{k}={v}"))
                            .collect::<Vec<_>>()
                            .join(",")
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.sort();
        out
    }

    pub(crate) fn statements(&self) -> String {
        self.db().stmts.join("\n")
    }

    pub(crate) fn dials(&self) -> usize {
        self.db().dials
    }

    /// Breaks every connection, as a server gone would.
    pub(crate) fn break_all(&self) {
        for c in &mut self.db().conns {
            if c.broken.is_none() {
                c.broken = Some(broken());
                c.work = None;
            }
        }
    }

    /// Whether every connection made was closed.
    pub(crate) fn all_closed(&self) -> bool {
        self.db().conns.iter().all(|c| c.closed)
    }
}

pub(crate) struct FakeConn {
    f: Fake,
    id: usize,
    version: String,
}

impl Db {
    fn conn(&mut self, id: usize) -> &mut ConnState {
        &mut self.conns[id]
    }

    /// Starts a statement: the fail hook's error, breaking the connection when it says so.
    fn begin(&mut self, id: usize, q: &str, args: &[String]) -> Result<(), Error> {
        if let Some(e) = &self.conn(id).broken {
            return Err(e.clone());
        }
        self.stmts.push(q.to_owned());
        if let Some(fail) = self.fail.clone() {
            if let Some(e) = fail(q, args) {
                if matches!(e, Error::Broken(_)) {
                    let c = self.conn(id);
                    c.broken = Some(e.clone());
                    c.work = None;
                }
                return Err(e);
            }
        }
        Ok(())
    }

    /// What a statement changes: the transaction's tables, or a copy of the committed ones that
    /// it commits.
    fn tables(&mut self, id: usize) -> Tables {
        match &self.conns[id].work {
            Some(w) => w.clone(),
            None => self.data.clone(),
        }
    }

    fn done(&mut self, id: usize, t: Tables) {
        if self.conns[id].work.is_some() {
            self.conns[id].work = Some(t);
        } else {
            self.data = t;
        }
    }

    fn touch(&mut self, id: usize, table: &str, k: &str) {
        let c = &mut self.conns[id];
        if c.work.is_some() {
            c.touched
                .entry(table.to_owned())
                .or_default()
                .insert(k.to_owned());
        }
    }

    fn key_of(&self, table: &str, row: &BTreeMap<String, String>) -> String {
        self.keys
            .get(table)
            .map(|k| {
                k.iter()
                    .map(|c| row.get(c).cloned().unwrap_or_default())
                    .collect::<Vec<_>>()
                    .join("|")
            })
            .unwrap_or_default()
    }
}

impl SinkConn for FakeConn {
    fn exec(&mut self, q: &str, args: &[Param<'_>]) -> Result<(), Error> {
        let args: Vec<String> = args.iter().map(text).collect();
        let mut d = self.f.db();
        let id = self.id;
        d.begin(id, q, &args)?;
        if q == "START TRANSACTION" {
            let data = d.data.clone();
            let c = d.conn(id);
            c.work = Some(data);
            c.touched.clear();
        } else if q == "COMMIT" {
            let work = d.conns[id].work.take().unwrap_or_default();
            let touched = std::mem::take(&mut d.conns[id].touched);
            for (table, keys) in touched {
                let t = d.data.entry(table.clone()).or_default();
                for k in keys {
                    match work.get(&table).and_then(|w| w.get(&k)) {
                        Some(r) => {
                            t.insert(k, r.clone());
                        }
                        None => {
                            t.remove(&k);
                        }
                    }
                }
            }
        } else if q.starts_with("SET ") || q == "SELECT 1" {
        } else if let Some(rest) = q.strip_prefix("CREATE TABLE IF NOT EXISTS ") {
            let table = unquote_table(rest.split(' ').next().unwrap_or_default());
            d.keys
                .entry(table)
                .or_insert_with(|| vec!["pipeline".to_owned()]);
        } else if let Some(rest) = q.strip_prefix("DELETE FROM ") {
            let (table, cond) = rest.split_once(" WHERE ").ok_or_else(|| syntax(q))?;
            let (target, _) = cond.split_once(" IN (").ok_or_else(|| syntax(q))?;
            let table = unquote_table(table);
            let cols = unquote_cols(target);
            let mut tabs = d.tables(id);
            for vals in args.chunks(cols.len()) {
                let row: BTreeMap<String, String> =
                    cols.iter().cloned().zip(vals.iter().cloned()).collect();
                let k = d.key_of(&table, &row);
                if tabs.get_mut(&table).and_then(|t| t.remove(&k)).is_some() {
                    d.touch(id, &table, &k);
                }
            }
            d.done(id, tabs);
        } else {
            return Err(syntax(q));
        }
        Ok(())
    }

    /// Upserts rows; a value "BAD" fails the statement whole, as a value a column refuses.
    fn insert_rows(
        &mut self,
        head: &str,
        rows: &[Vec<Param<'_>>],
        tail: &str,
    ) -> Result<(), Error> {
        let rows: Vec<Vec<String>> = rows.iter().map(|r| r.iter().map(text).collect()).collect();
        let args: Vec<String> = rows.iter().flatten().cloned().collect();
        let mut d = self.f.db();
        let id = self.id;
        d.begin(id, head, &args)?;
        let q = format!("{head} {tail}");
        let rest = head
            .strip_prefix("INSERT INTO ")
            .ok_or_else(|| syntax(&q))?;
        let (table, cols) = rest.split_once(" (").ok_or_else(|| syntax(&q))?;
        let cols = cols.strip_suffix(") VALUES").ok_or_else(|| syntax(&q))?;
        if !tail.starts_with("ON DUPLICATE KEY UPDATE ") {
            return Err(syntax(&q));
        }
        let table = unquote_table(table);
        if !d.keys.contains_key(&table) {
            return Err(server(1146, "42S02", &format!("no table {table}")));
        }
        if args.iter().any(|a| a == "BAD") {
            return Err(server(1366, "HY000", "Incorrect value"));
        }
        let cols = unquote_cols(cols);
        let mut tabs = d.tables(id);
        for r in &rows {
            let row: BTreeMap<String, String> =
                cols.iter().cloned().zip(r.iter().cloned()).collect();
            let k = d.key_of(&table, &row);
            let t = tabs.entry(table.clone()).or_default();
            let merged = match t.get(&k) {
                Some(old) => {
                    let mut m = old.clone();
                    m.extend(row);
                    m
                }
                None => row,
            };
            t.insert(k.clone(), merged);
            d.touch(id, &table, &k);
        }
        d.done(id, tabs);
        Ok(())
    }

    /// Answers the checkpoint's SELECT from the committed rows, or the transaction's.
    fn query_row(&mut self, q: &str, args: &[Param<'_>]) -> Result<Option<Vec<String>>, Error> {
        let args: Vec<String> = args.iter().map(text).collect();
        let mut d = self.f.db();
        let id = self.id;
        d.begin(id, q, &args)?;
        let table = q
            .strip_prefix("SELECT `lineage`, `position` FROM ")
            .and_then(|r| r.strip_suffix(" WHERE `pipeline` = ?"))
            .ok_or_else(|| syntax(q))?;
        let tabs = d.tables(id);
        let key = args.first().cloned().unwrap_or_default();
        Ok(tabs
            .get(&unquote_table(table))
            .and_then(|t| t.get(&key))
            .map(|r| {
                vec![
                    r.get("lineage").cloned().unwrap_or_default(),
                    r.get("position").cloned().unwrap_or_default(),
                ]
            }))
    }

    fn server_version(&self) -> &str {
        &self.version
    }

    fn broken(&self) -> bool {
        self.f.db().conns[self.id].broken.is_some()
    }

    fn close(&mut self) {
        let mut d = self.f.db();
        let c = d.conn(self.id);
        c.work = None;
        c.closed = true;
        if c.broken.is_none() {
            c.broken = Some(Error::Closed);
        }
    }
}
