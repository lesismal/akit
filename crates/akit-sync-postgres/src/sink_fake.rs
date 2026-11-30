//! A PostgreSQL backend in the process for the sink's tests (fit's `sink/fake_test.go`): it
//! understands the statements the sink makes (tables of rows by key, transactions with
//! savepoints, multi-row upserts and deletes, temporary tables and COPY, the checkpoint's
//! table), over the protocol the client speaks, on `std` threads. Every statement is logged, and
//! `inject` may fail any of them.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::type_complexity
)]

use std::collections::{BTreeMap, HashMap};
use std::io::{BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use akit_sync::Ctx;
use akit_sync_net::Net;

use crate::sink::Dial;
use crate::wire::{Config, Conn, SslMode};

/// A row's columns, by quoted name, `None` for NULL.
pub(crate) type Row = BTreeMap<String, Option<String>>;
type Tables = HashMap<String, HashMap<String, Row>>;
/// Asked about each statement and its arguments: an SQLSTATE fails it, `drop` closes the
/// connection.
pub(crate) type Inject = Box<dyn FnMut(&str, &[Option<String>]) -> String + Send>;

#[derive(Default)]
struct State {
    tables: Tables,
    log: Vec<String>,
    conns: usize,
    inject: Option<Inject>,
    fails: Vec<String>,
}

/// The fake server.
pub(crate) struct Fake {
    addr: String,
    st: Arc<Mutex<State>>,
}

fn net() -> Net {
    static NET: OnceLock<Net> = OnceLock::new();
    NET.get_or_init(|| Net::own().unwrap()).clone()
}

fn lock(st: &Mutex<State>) -> MutexGuard<'_, State> {
    st.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Drop for Fake {
    fn drop(&mut self) {
        let fails = lock(&self.st).fails.clone();
        if !std::thread::panicking() && !fails.is_empty() {
            panic!("the fake: {fails:?}");
        }
    }
}

impl Fake {
    pub(crate) fn new() -> Fake {
        let ln = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = ln.local_addr().unwrap().to_string();
        let st: Arc<Mutex<State>> = Arc::default();
        let st2 = Arc::clone(&st);
        std::thread::spawn(move || {
            for nc in ln.incoming() {
                let Ok(nc) = nc else { return };
                lock(&st2).conns += 1;
                let st = Arc::clone(&st2);
                std::thread::spawn(move || serve(&st, nc));
            }
        });
        Fake { addr, st }
    }

    pub(crate) fn addr(&self) -> &str {
        &self.addr
    }

    /// Connections to it, without TLS, as user `akit`.
    pub(crate) fn dial(&self) -> Dial {
        dial_to(&self.addr)
    }

    pub(crate) fn set_inject(
        &self,
        f: impl FnMut(&str, &[Option<String>]) -> String + Send + 'static,
    ) {
        lock(&self.st).inject = Some(Box::new(f));
    }

    pub(crate) fn clear_inject(&self) {
        lock(&self.st).inject = None;
    }

    /// A copy of a table's rows, by key.
    pub(crate) fn table(&self, name: &str) -> HashMap<String, Row> {
        lock(&self.st).tables.get(name).cloned().unwrap_or_default()
    }

    pub(crate) fn statements(&self) -> Vec<String> {
        lock(&self.st).log.clone()
    }

    pub(crate) fn clear_log(&self) {
        lock(&self.st).log.clear();
    }

    pub(crate) fn conns(&self) -> usize {
        lock(&self.st).conns
    }
}

/// Connections to `addr`, without TLS, as user `akit`.
pub(crate) fn dial_to(addr: &str) -> Dial {
    let addr = addr.to_owned();
    Arc::new(move |ctx: &Ctx| {
        Conn::connect(
            &net(),
            ctx,
            Config {
                address: addr.clone(),
                user: "akit".into(),
                ssl_mode: SslMode::Disable,
                timeout: Duration::from_secs(60),
                ..Config::default()
            },
        )
    })
}

/// A table's rows as text, sorted, each its columns in order, `NULL` for null.
pub(crate) fn dump(t: &HashMap<String, Row>, cols: &[&str]) -> String {
    let mut lines: Vec<String> = t
        .values()
        .map(|r| {
            cols.iter()
                .map(|c| {
                    r.get(&format!("\"{c}\""))
                        .cloned()
                        .flatten()
                        .unwrap_or_else(|| "NULL".into())
                })
                .collect::<Vec<_>>()
                .join("|")
        })
        .collect();
    lines.sort();
    format!("[{}]", lines.join(" "))
}

/// The key of a row of `vals`.
pub(crate) fn key_of(vals: &[Option<String>]) -> String {
    vals.iter()
        .map(|v| match v {
            None => "NULL".to_owned(),
            Some(s) => format!("{s:?}"),
        })
        .collect::<Vec<_>>()
        .join(",")
}

struct Temp {
    rows: Vec<Vec<Option<String>>>,
}

/// One connection's state.
struct Session {
    st: Arc<Mutex<State>>,
    r: BufReader<TcpStream>,
    w: TcpStream,
    in_tx: bool,
    aborted: bool,
    work: Tables,
    savepoints: Vec<Tables>,
    temp: HashMap<String, Temp>,
    sql: String,
}

fn u32b(v: u32) -> Vec<u8> {
    v.to_be_bytes().to_vec()
}

fn u16b(v: u16) -> Vec<u8> {
    v.to_be_bytes().to_vec()
}

fn cs(s: &str) -> Vec<u8> {
    let mut b = s.as_bytes().to_vec();
    b.push(0);
    b
}

fn serve(st: &Arc<Mutex<State>>, nc: TcpStream) {
    // A hang guard.
    let _ = nc.set_read_timeout(Some(Duration::from_secs(60)));
    let _ = nc.set_write_timeout(Some(Duration::from_secs(60)));
    let w = nc.try_clone().unwrap();
    let mut s = Session {
        st: Arc::clone(st),
        r: BufReader::new(nc),
        w,
        in_tx: false,
        aborted: false,
        work: Tables::new(),
        savepoints: Vec::new(),
        temp: HashMap::new(),
        sql: String::new(),
    };
    let mut n = [0u8; 4];
    if s.r.read_exact(&mut n).is_err() {
        return;
    }
    let n = u32::from_be_bytes(n) as usize;
    if n < 8 {
        return;
    }
    let mut rest = vec![0u8; n - 4];
    if s.r.read_exact(&mut rest).is_err() {
        return;
    }
    s.send(b'R', &[&u32b(0)]);
    s.send(b'S', &[&cs("server_version"), &cs("16.4")]);
    s.send(b'K', &[&u32b(1), &u32b(2)]);
    s.ready();
    loop {
        let (t, body) = s.read();
        match t {
            0 | b'X' => return,
            b'Q' => {
                let sql =
                    String::from_utf8_lossy(body.split(|&c| c == 0).next().unwrap_or_default())
                        .into_owned();
                if !s.query(&sql) {
                    return;
                }
            }
            b'P' => {
                let mut parts = body.split(|&c| c == 0);
                parts.next();
                s.sql = String::from_utf8_lossy(parts.next().unwrap_or_default()).into_owned();
            }
            b'D' => {}
            b'S' => {
                // The Sync after Parse and Describe.
                s.send(b'1', &[]);
                let np = params_in(&s.sql);
                let mut b = u16b(np as u16);
                for _ in 0..np {
                    b.extend(u32b(25));
                }
                s.send(b't', &[&b]);
                s.send(b'n', &[]);
                s.ready();
            }
            b'B' => {
                let args = parse_bind(&body);
                s.read(); // Execute
                s.read(); // Sync
                s.send(b'2', &[]);
                let sql = s.sql.clone();
                let (tag, code) = s.exec(&sql, &args);
                if code == "drop" {
                    return;
                }
                s.result(&tag, &code);
            }
            _ => return,
        }
    }
}

/// The highest `$n` in `sql`.
fn params_in(sql: &str) -> usize {
    let mut np = 0;
    let b = sql.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'$' {
            let mut j = i + 1;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            if let Ok(n) = sql[i + 1..j].parse::<usize>() {
                np = np.max(n);
            }
            i = j;
        } else {
            i += 1;
        }
    }
    np
}

fn parse_bind(b: &[u8]) -> Vec<Option<String>> {
    let mut i = 0;
    for _ in 0..2 {
        while b[i] != 0 {
            i += 1;
        }
        i += 1;
    }
    let nf = u16::from_be_bytes([b[i], b[i + 1]]) as usize;
    i += 2 + 2 * nf;
    let np = u16::from_be_bytes([b[i], b[i + 1]]) as usize;
    i += 2;
    let mut args = Vec::with_capacity(np);
    for _ in 0..np {
        let n = i32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        i += 4;
        if n < 0 {
            args.push(None);
            continue;
        }
        let n = n as usize;
        args.push(Some(String::from_utf8_lossy(&b[i..i + n]).into_owned()));
        i += n;
    }
    args
}

/// An `INSERT`'s parts: the table, its columns, the rows' source (`VALUES ...` or `SELECT ...
/// FROM tmp`), the conflict's keys, and whether it does nothing.
struct Insert<'a> {
    table: &'a str,
    cols: Vec<String>,
    from: Option<&'a str>,
    keys: Vec<String>,
    nothing: bool,
}

fn split_cols(s: &str) -> Vec<String> {
    s.split(',').map(str::to_owned).collect()
}

fn parse_insert(sql: &str) -> Option<Insert<'_>> {
    let rest = sql.strip_prefix("INSERT INTO ")?;
    let (table, rest) = rest.split_once(" (")?;
    let (cols, rest) = rest.split_once(") ")?;
    let (head, conflict) = rest.rsplit_once(" ON CONFLICT (")?;
    let (keys, action) = conflict.split_once(") DO ")?;
    let nothing = action == "NOTHING";
    if !nothing && !action.starts_with("UPDATE SET ") {
        return None;
    }
    let from = if head.starts_with("VALUES ") {
        None
    } else {
        let r = head.strip_prefix("SELECT ")?;
        Some(r.split_once(" FROM ")?.1)
    };
    Some(Insert {
        table,
        cols: split_cols(cols),
        from,
        keys: split_cols(keys),
        nothing,
    })
}

/// A `DELETE`'s table and key columns.
fn parse_delete(sql: &str) -> Option<(&str, Vec<String>)> {
    let rest = sql.strip_prefix("DELETE FROM ")?;
    let (table, rest) = rest.split_once(" WHERE ")?;
    let (keys, _) = rest.split_once(" IN (")?;
    let keys = keys.trim_start_matches('(').trim_end_matches(')');
    Some((table, split_cols(keys)))
}

const SELECT_CK: &str = r#"SELECT "lineage", "position" FROM "#;

impl Session {
    fn read(&mut self) -> (u8, Vec<u8>) {
        let mut hdr = [0u8; 5];
        if self.r.read_exact(&mut hdr).is_err() {
            return (0, Vec::new());
        }
        let n = u32::from_be_bytes(hdr[1..].try_into().unwrap()) as usize;
        let mut b = vec![0u8; n.saturating_sub(4)];
        if self.r.read_exact(&mut b).is_err() {
            return (0, Vec::new());
        }
        (hdr[0], b)
    }

    fn send(&mut self, t: u8, parts: &[&[u8]]) {
        let body: Vec<u8> = parts.concat();
        let mut m = vec![t];
        m.extend(u32b(body.len() as u32 + 4));
        m.extend(body);
        let _ = self.w.write_all(&m);
    }

    fn ready(&mut self) {
        let s = if self.aborted {
            b'E'
        } else if self.in_tx {
            b'T'
        } else {
            b'I'
        };
        self.send(b'Z', &[&[s]]);
    }

    fn result(&mut self, tag: &str, code: &str) {
        if code.is_empty() {
            self.send(b'C', &[&cs(tag)]);
        } else {
            if self.in_tx {
                self.aborted = true;
            }
            self.send(
                b'E',
                &[
                    &cs("SERROR"),
                    &cs(&format!("C{code}")),
                    &cs("Mthe fake refuses it"),
                    &[0],
                ],
            );
        }
        self.ready();
    }

    /// Runs a simple query, and reports whether the connection goes on.
    fn query(&mut self, sql: &str) -> bool {
        if sql == "SELECT 1" {
            let field = [
                cs("?column?"),
                u32b(0),
                u16b(0),
                u32b(23),
                u16b(4),
                u32b(0xFFFF_FFFF),
                u16b(0),
            ]
            .concat();
            self.send(b'T', &[&u16b(1), &field]);
            self.send(b'D', &[&u16b(1), &u32b(1), b"1"]);
            self.send(b'C', &[&cs("SELECT 1")]);
            self.ready();
            return true;
        }
        if sql.starts_with("COPY ") {
            return self.copy(sql);
        }
        if sql.starts_with(SELECT_CK) {
            return self.select_ck(sql);
        }
        let (tag, code) = self.exec(sql, &[]);
        if code == "drop" {
            return false;
        }
        self.result(&tag, &code);
        true
    }

    /// Answers the checkpoint's `SELECT` from the committed rows.
    fn select_ck(&mut self, sql: &str) -> bool {
        let rest = &sql[SELECT_CK.len()..];
        let (table, name) = rest
            .split_once(r#" WHERE "pipeline" = '"#)
            .map(|(t, n)| (t.to_owned(), n.trim_end_matches('\'').to_owned()))
            .unwrap_or_default();
        let st = Arc::clone(&self.st);
        let mut g = lock(&st);
        g.log.push(sql.to_owned());
        let code = match &mut g.inject {
            Some(f) => f(sql, &[]),
            None => String::new(),
        };
        let row = g
            .tables
            .get(&table)
            .and_then(|t| t.get(&key_of(&[Some(name)])))
            .cloned();
        drop(g);
        match code.as_str() {
            "drop" => return false,
            "" => {}
            c => {
                self.result("", c);
                return true;
            }
        }
        let field = |n: &str| {
            [
                cs(n),
                u32b(0),
                u16b(0),
                u32b(25),
                u16b(0xFFFF),
                u32b(0xFFFF_FFFF),
                u16b(0),
            ]
            .concat()
        };
        self.send(b'T', &[&u16b(2), &field("lineage"), &field("position")]);
        if let Some(r) = row {
            let l = r["\"lineage\""].clone().unwrap_or_default();
            let p = r["\"position\""].clone().unwrap_or_default();
            self.send(
                b'D',
                &[
                    &u16b(2),
                    &u32b(l.len() as u32),
                    l.as_bytes(),
                    &u32b(p.len() as u32),
                    p.as_bytes(),
                ],
            );
        }
        self.send(b'C', &[&cs("SELECT 1")]);
        self.ready();
        true
    }

    fn end(&mut self) {
        self.in_tx = false;
        self.aborted = false;
        self.work.clear();
        self.savepoints.clear();
        self.temp.clear();
    }

    /// Runs a statement, returning its tag or an SQLSTATE.
    fn exec(&mut self, sql: &str, args: &[Option<String>]) -> (String, String) {
        let st = Arc::clone(&self.st);
        let mut g = lock(&st);
        g.log.push(sql.to_owned());
        if let Some(f) = &mut g.inject {
            let code = f(sql, args);
            if !code.is_empty() {
                return (String::new(), code);
            }
        }
        let ok = |t: &str| (t.to_owned(), String::new());
        match sql {
            "BEGIN" => {
                self.in_tx = true;
                self.aborted = false;
                self.work = g.tables.clone();
                self.savepoints.clear();
                return ok("BEGIN");
            }
            "COMMIT" => {
                if !self.aborted {
                    g.tables = std::mem::take(&mut self.work);
                }
                self.end();
                return ok("COMMIT");
            }
            "ROLLBACK" => {
                self.end();
                return ok("ROLLBACK");
            }
            _ => {}
        }
        if sql.starts_with("ROLLBACK TO SAVEPOINT ") {
            self.work = self.savepoints.last().cloned().unwrap_or_default();
            self.aborted = false;
            return ok("ROLLBACK");
        }
        if self.aborted {
            return (String::new(), "25P02".into());
        }
        if sql.starts_with("SAVEPOINT ") {
            self.savepoints.push(self.work.clone());
            return ok("SAVEPOINT");
        }
        if sql.starts_with("CREATE TABLE IF NOT EXISTS ") {
            return ok("CREATE TABLE");
        }
        if !self.in_tx {
            g.fails.push(format!("{sql} outside a transaction"));
            return (String::new(), "25000".into());
        }
        if sql.starts_with("COPY ") {
            return ok("COPY");
        }
        if let Some(rest) = sql.strip_prefix("CREATE TEMPORARY TABLE ") {
            let Some((tmp, _)) = rest.split_once(" ON COMMIT DROP AS SELECT ") else {
                g.fails.push(format!("the fake does not know {sql:?}"));
                return (String::new(), "42601".into());
            };
            self.temp.insert(tmp.to_owned(), Temp { rows: Vec::new() });
            return ok("SELECT 0");
        }
        if let Some(ins) = parse_insert(sql) {
            let rows: Vec<Vec<Option<String>>> = match ins.from {
                Some(tmp) => match self.temp.get(tmp) {
                    Some(t) => t.rows.clone(),
                    None => return (String::new(), "42P01".into()),
                },
                None => args.chunks(ins.cols.len()).map(<[_]>::to_vec).collect(),
            };
            return self.upsert(ins.table, &ins.cols, &ins.keys, ins.nothing, &rows);
        }
        if let Some((table, keys)) = parse_delete(sql) {
            let t = self.work.entry(table.to_owned()).or_default();
            let mut n = 0;
            for k in args.chunks(keys.len()) {
                if t.remove(&key_of(k)).is_some() {
                    n += 1;
                }
            }
            return ok(&format!("DELETE {n}"));
        }
        g.fails.push(format!("the fake does not know {sql:?}"));
        (String::new(), "42601".into())
    }

    fn upsert(
        &mut self,
        table: &str,
        cols: &[String],
        keys: &[String],
        nothing: bool,
        rows: &[Vec<Option<String>>],
    ) -> (String, String) {
        let t = self.work.entry(table.to_owned()).or_default();
        let at: HashMap<&str, usize> = cols
            .iter()
            .enumerate()
            .map(|(i, c)| (c.as_str(), i))
            .collect();
        let mut seen = std::collections::HashSet::new();
        for r in rows {
            let kv: Vec<Option<String>> = keys.iter().map(|k| r[at[k.as_str()]].clone()).collect();
            let k = key_of(&kv);
            if !seen.insert(k.clone()) {
                return (String::new(), "21000".into());
            }
            let old = t.get(&k);
            if old.is_some() && nothing {
                continue;
            }
            let mut next = old.cloned().unwrap_or_default();
            for (i, c) in cols.iter().enumerate() {
                next.insert(c.clone(), r[i].clone());
            }
            t.insert(k, next);
        }
        (format!("INSERT 0 {}", rows.len()), String::new())
    }

    /// Runs a `COPY FROM STDIN` into a temporary table.
    fn copy(&mut self, sql: &str) -> bool {
        let (tag, mut code) = self.exec(sql, &[]);
        if code == "drop" {
            return false;
        }
        let tmp = sql
            .strip_prefix("COPY ")
            .and_then(|r| r.split_once(" ("))
            .map(|(t, _)| t.to_owned())
            .unwrap_or_default();
        if code.is_empty() && !self.temp.contains_key(&tmp) {
            code = "42P01".into();
        }
        if !code.is_empty() {
            self.result(&tag, &code);
            return true;
        }
        self.send(b'G', &[&[0], &u16b(0)]);
        let mut data = Vec::new();
        loop {
            let (t, body) = self.read();
            match t {
                b'd' => data.extend(body),
                b'c' => {
                    let text = String::from_utf8_lossy(&data).into_owned();
                    let mut n = 0;
                    let rows = &mut self.temp.get_mut(&tmp).unwrap().rows;
                    for line in text.strip_suffix('\n').unwrap_or(&text).split('\n') {
                        rows.push(line.split('\t').map(unescape_copy).collect());
                        n += 1;
                    }
                    self.result(&format!("COPY {n}"), "");
                    return true;
                }
                b'f' => {
                    self.result("", "57014");
                    return true;
                }
                _ => return false,
            }
        }
    }
}

fn unescape_copy(s: &str) -> Option<String> {
    if s == "\\N" {
        return None;
    }
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some(o) => out.push(o),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    Some(out)
}
