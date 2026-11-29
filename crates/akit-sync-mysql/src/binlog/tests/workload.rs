//! The binlogs captured from each server version decode to the rows their workload wrote (fit's
//! `workload_test.go`'s `TestCapturedBinlogs`). The workload, `testdata/workload.json`, is fit's:
//! the statements fit's interop test ran on each server, and the rows the binlog must decode to.
//! Each table map is completed from the workload's description, as a source completes it from
//! `information_schema`, after checking that the optional metadata it has agrees.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use akit_config::value::{Value as JsonValue, parse};
use akit_sync::Value;

use super::super::*;

/// The captured files, by the server that wrote them.
pub(crate) const CAPTURED: [&str; 5] =
    ["mysql57", "mysql80", "mysql84", "mariadb1011", "mariadb11"];

/// A captured file's bytes.
pub(crate) fn captured(name: &str) -> Vec<u8> {
    let path = format!("{}/testdata/{name}.binlog", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// A column of the workload's description.
#[derive(Debug, Clone, Default)]
struct ColumnSpec {
    name: String,
    unsigned: bool,
    binary: bool,
    enum_values: Option<Vec<String>>,
    set_values: Option<Vec<String>>,
}

#[derive(Debug, Clone)]
struct TableSpec {
    name: String,
    columns: Vec<ColumnSpec>,
}

/// A column's value wanted: its kind and text.
type Image = BTreeMap<String, (String, String)>;

#[derive(Debug, Clone)]
struct WantRow {
    op: String,
    table: String,
    before: Option<Image>,
    after: Option<Image>,
    only: Vec<String>,
}

#[derive(Debug)]
struct Workload {
    tables: Vec<TableSpec>,
    want: Vec<WantRow>,
}

fn s(v: Option<&JsonValue>) -> String {
    match v {
        Some(JsonValue::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn b(v: Option<&JsonValue>) -> bool {
    matches!(v, Some(JsonValue::Bool(true)))
}

fn arr(v: Option<&JsonValue>) -> &[JsonValue] {
    match v {
        Some(JsonValue::Array(a)) => a,
        _ => &[],
    }
}

fn strings(v: Option<&JsonValue>) -> Option<Vec<String>> {
    v.map(|_| arr(v).iter().map(|x| s(Some(x))).collect())
}

fn image(v: Option<&JsonValue>) -> Option<Image> {
    let Some(JsonValue::Object(ms)) = v else {
        return None;
    };
    Some(
        ms.iter()
            .map(|(k, v)| {
                let a = arr(Some(v));
                (k.clone(), (s(a.first()), s(a.get(1))))
            })
            .collect(),
    )
}

fn load_workload() -> Workload {
    let path = format!("{}/testdata/workload.json", env!("CARGO_MANIFEST_DIR"));
    let src = std::fs::read_to_string(&path).unwrap();
    let w = parse(&src).unwrap();
    let tables = arr(w.get("tables"))
        .iter()
        .map(|t| TableSpec {
            name: s(t.get("name")),
            columns: arr(t.get("columns"))
                .iter()
                .map(|c| ColumnSpec {
                    name: s(c.get("name")),
                    unsigned: b(c.get("unsigned")),
                    binary: b(c.get("binary")),
                    enum_values: strings(c.get("enum")),
                    set_values: strings(c.get("set")),
                })
                .collect(),
        })
        .collect();
    let want = arr(w.get("want"))
        .iter()
        .map(|r| WantRow {
            op: s(r.get("op")),
            table: s(r.get("table")),
            before: image(r.get("before")),
            after: image(r.get("after")),
            only: strings(r.get("only")).unwrap_or_default(),
        })
        .collect();
    Workload { tables, want }
}

/// Whether a step or a want of `only` applies to `server`.
fn applies(only: &[String], server: &str) -> bool {
    only.is_empty() || only.iter().any(|p| server.starts_with(p.as_str()))
}

/// The database the workload runs in.
const WORKLOAD_DB: &str = "fit_binlog";

/// A row decoded, with the names of its table's columns.
#[derive(Debug)]
struct GotRow {
    op: String,
    table: String,
    names: Vec<String>,
    before: Option<Vec<Value>>,
    after: Option<Vec<Value>>,
}

/// What a binlog file of the workload decoded to.
struct Decoded {
    events: Vec<Event>,
    rows: Vec<GotRow>,
}

/// Completes table map `tm` of `server` from the workload's description, after checking the
/// optional metadata it has agrees; what disagrees goes to `errs`.
fn complete(tables: &[TableSpec], server: &str, tm: &mut TableMap, errs: &mut Vec<String>) {
    for spec in tables.iter().filter(|t| t.name == tm.table) {
        let metadata = tm.metadata;
        for (i, (s, c)) in spec.columns.iter().zip(tm.columns.iter_mut()).enumerate() {
            let at = format!("{server}: {}.{} column {i}", tm.table, s.name);
            if metadata & (1 << META_COLUMN_NAME) != 0 && c.name != s.name {
                errs.push(format!("{at}: name {:?}", c.name));
            }
            if metadata & (1 << META_SIGNEDNESS) != 0 && c.unsigned != s.unsigned {
                errs.push(format!("{at}: unsigned {}", c.unsigned));
            }
            if c.charset != 0 && (c.charset == CHARSET_BINARY) != s.binary {
                errs.push(format!("{at}: charset {}", c.charset));
            }
            if c.enum_values.is_some() && c.enum_values != s.enum_values {
                errs.push(format!("{at}: enum {:?}", c.enum_values));
            }
            if c.set_values.is_some() && c.set_values != s.set_values {
                errs.push(format!("{at}: set {:?}", c.set_values));
            }
            c.name.clone_from(&s.name);
            c.unsigned = s.unsigned;
            c.enum_values.clone_from(&s.enum_values);
            c.set_values.clone_from(&s.set_values);
            if c.charset == 0 {
                // utf8mb4_general_ci, or binary.
                c.charset = if s.binary { CHARSET_BINARY } else { 45 };
            }
        }
    }
}

impl Workload {
    fn decode_file(self: &Arc<Self>, server: &str, file: &[u8], errs: &mut Vec<String>) -> Decoded {
        let mut r = Reader::new(file).unwrap();
        let hook_errs = Arc::new(Mutex::new(Vec::new()));
        {
            let w = Arc::clone(self);
            let he = Arc::clone(&hook_errs);
            let server = server.to_owned();
            r.decoder.on_table_map = Some(Box::new(move |tm: &mut TableMap| {
                if tm.schema == WORKLOAD_DB {
                    complete(&w.tables, &server, tm, &mut he.lock().unwrap());
                }
            }));
        }
        let mut out = Decoded {
            events: Vec::new(),
            rows: Vec::new(),
        };
        fn walk(ev: Event, out: &mut Decoded) {
            match &ev.body {
                Body::Payload(p) => {
                    for e in p.events.clone() {
                        walk(e, out);
                    }
                }
                Body::Rows(b) => {
                    if let Some(t) = b.table.as_ref().filter(|t| t.schema == WORKLOAD_DB) {
                        let names: Vec<String> = t.columns.iter().map(|c| c.name.clone()).collect();
                        for row in &b.rows {
                            out.rows.push(GotRow {
                                op: b.kind.to_string(),
                                table: t.table.clone(),
                                names: names.clone(),
                                before: row.before.clone(),
                                after: row.after.clone(),
                            });
                        }
                    }
                }
                _ => {}
            }
            out.events.push(ev);
        }
        loop {
            match r.next_event() {
                Ok(Some(ev)) => walk(ev, &mut out),
                Ok(None) => break,
                Err(e) => panic!("{server}: {e}"),
            }
        }
        errs.extend(hook_errs.lock().unwrap().drain(..));
        out
    }

    /// Compares the rows decoded with the workload's.
    fn check(&self, server: &str, got: &[GotRow], errs: &mut Vec<String>) {
        let want: Vec<&WantRow> = self
            .want
            .iter()
            .filter(|r| applies(&r.only, server))
            .collect();
        for i in 0..want.len().max(got.len()) {
            let (Some(w), Some(g)) = (want.get(i), got.get(i)) else {
                errs.push(format!(
                    "{server}: row {i}: got {:?}, want {:?}",
                    got.get(i),
                    want.get(i)
                ));
                continue;
            };
            if g.op != w.op || g.table != w.table {
                errs.push(format!(
                    "{server}: row {i} is {} {}, want {} {}",
                    g.op, g.table, w.op, w.table
                ));
                continue;
            }
            let at = format!("{server}: row {i} ({} {})", g.op, g.table);
            check_image(
                &format!("{at} before"),
                &g.names,
                g.before.as_deref(),
                w.before.as_ref(),
                errs,
            );
            check_image(
                &format!("{at} after"),
                &g.names,
                g.after.as_deref(),
                w.after.as_ref(),
                errs,
            );
        }
    }
}

fn check_image(
    at: &str,
    names: &[String],
    got: Option<&[Value]>,
    want: Option<&Image>,
    errs: &mut Vec<String>,
) {
    let Some(want) = want else {
        if got.is_some() {
            errs.push(format!("{at}: an image not expected"));
        }
        return;
    };
    let null = ("null".to_owned(), String::new());
    for (i, v) in got.unwrap_or_default().iter().enumerate() {
        let wv = want.get(&names[i]).unwrap_or(&null);
        if let Err(e) = same_value(v, &wv.0, &wv.1) {
            errs.push(format!("{at}: {}: {e}", names[i]));
        }
    }
    for n in want.keys() {
        if !names.contains(n) {
            errs.push(format!("{at}: no column {n}"));
        }
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|c| format!("{c:02x}")).collect()
}

/// The instant of an RFC 3339 time in UTC (`Z`), as seconds and nanoseconds.
fn parse_utc(s: &str) -> Option<(i64, u32)> {
    let s = s.strip_suffix('Z')?;
    let (date, time) = s.split_once('T')?;
    let mut d = date.split('-').map(|x| x.parse::<i64>().ok());
    let (y, mo, da) = (d.next()??, d.next()??, d.next()??);
    let (hms, frac) = time.split_once('.').unwrap_or((time, ""));
    let mut t = hms.split(':').map(|x| x.parse::<i64>().ok());
    let (h, mi, se) = (t.next()??, t.next()??, t.next()??);
    let nanos = if frac.is_empty() {
        0
    } else {
        format!("{frac:0<9}").get(..9)?.parse().ok()?
    };
    let days = akit_observe::time::days_from_civil(y, mo as u32, da as u32);
    Some((days * 86400 + h * 3600 + mi * 60 + se, nanos))
}

/// A JSON document normalized: objects' members sorted by key, numbers as written (Go's
/// `json.Decoder.UseNumber` and `reflect.DeepEqual`).
fn normal(v: &JsonValue) -> String {
    match v {
        JsonValue::Object(ms) => {
            let mut ms: Vec<(String, String)> =
                ms.iter().map(|(k, v)| (k.clone(), normal(v))).collect();
            ms.sort();
            let body: Vec<String> = ms.iter().map(|(k, v)| format!("{k:?}:{v}")).collect();
            format!("{{{}}}", body.join(","))
        }
        JsonValue::Array(a) => {
            let body: Vec<String> = a.iter().map(normal).collect();
            format!("[{}]", body.join(","))
        }
        JsonValue::String(s) => format!("{s:?}"),
        JsonValue::Number(n) => n.clone(),
        JsonValue::Bool(b) => b.to_string(),
        JsonValue::Null => "null".to_owned(),
    }
}

fn same_json(a: &str, b: &str) -> bool {
    match (parse(a), parse(b)) {
        (Ok(x), Ok(y)) => normal(&x) == normal(&y),
        _ => false,
    }
}

fn same_value(v: &Value, kind: &str, text: &str) -> Result<(), String> {
    let ok = match (kind, v) {
        ("null", Value::Null) => true,
        ("int", Value::Int(i)) => i.to_string() == text,
        ("uint", Value::Uint(u)) => u.to_string() == text,
        ("float", Value::Float(f)) => text.parse::<f64>().is_ok_and(|w| w == *f),
        ("decimal", Value::Decimal(s)) | ("string", Value::String(s)) => s == text,
        ("repeat", Value::String(s)) => text
            .split_once('|')
            .is_some_and(|(p, n)| *s == p.repeat(n.parse().unwrap_or(0))),
        // A string of a charset not UTF-8 (latin1): its bytes, as Bytes when they are not
        // UTF-8, which fit holds in a Go string.
        ("stringhex", Value::String(s)) => hex(s.as_bytes()) == text,
        ("stringhex", Value::Bytes(b)) => hex(b) == text,
        ("hex", Value::Bytes(b)) => hex(b) == text,
        ("date", Value::Date(d)) => format!("{:04}-{:02}-{:02}", d.year, d.month, d.day) == text,
        ("time", Value::Time(t)) => parse_utc(text) == Some((t.secs, t.nanos)),
        ("json", Value::Json(s)) | ("json-string", Value::String(s)) => same_json(s, text),
        (
            "null" | "int" | "uint" | "float" | "decimal" | "string" | "repeat" | "stringhex"
            | "hex" | "date" | "time" | "json" | "json-string",
            _,
        ) => false,
        _ => return Err(format!("unknown kind {kind:?}")),
    };
    if ok {
        Ok(())
    } else {
        Err(format!("{v:?}, want {kind} {text:?}"))
    }
}

/// The events of a workload's binlog besides its rows: those each server must have written.
fn check_events(server: &str, events: &[Event], errs: &mut Vec<String>) {
    let mut seen: BTreeMap<EventType, usize> = BTreeMap::new();
    let (mut queries, mut rows_queries) = (Vec::new(), Vec::new());
    let mut tagged = false;
    for ev in events {
        *seen.entry(ev.header.event_type).or_default() += 1;
        match &ev.body {
            Body::Query(q) => queries.push(q.sql.clone()),
            Body::RowsQuery(q) => rows_queries.push(q.sql.clone()),
            Body::Gtid(g) => tagged |= g.tag == "fit",
            _ => {}
        }
    }
    let n = |t: EventType| seen.get(&t).copied().unwrap_or(0);
    if n(EventType::FORMAT_DESCRIPTION) != 1
        || n(EventType::ROTATE) != 1
        || n(EventType::TABLE_MAP) == 0
    {
        errs.push(format!("{server}: events {seen:?}"));
    }
    if !queries
        .join("\n")
        .contains("ALTER TABLE num ADD COLUMN extra INT")
    {
        errs.push(format!(
            "{server}: no ALTER TABLE among the queries {queries:?}"
        ));
    }
    if !rows_queries
        .join("\n")
        .contains("DELETE FROM num WHERE id = 3")
    {
        errs.push(format!(
            "{server}: no DELETE among the rows queries {rows_queries:?}"
        ));
    }
    let mysql = server.starts_with("mysql");
    if mysql
        && (n(EventType::GTID) == 0 || n(EventType::PREVIOUS_GTIDS) != 1 || n(EventType::XID) == 0)
    {
        errs.push(format!("{server}: GTID events {seen:?}"));
    }
    if server.starts_with("mysql8") && n(EventType::PARTIAL_UPDATE_ROWS) == 0 {
        errs.push(format!("{server}: no partial update events {seen:?}"));
    }
    if server == "mysql80" && n(EventType::TRANSACTION_PAYLOAD) == 0 {
        errs.push(format!("{server}: no transaction payload {seen:?}"));
    }
    if server == "mysql84" && !tagged {
        errs.push(format!("{server}: no tagged GTID"));
    }
    if !mysql
        && (n(EventType::MARIA_GTID) == 0
            || n(EventType::MARIA_GTID_LIST) != 1
            || n(EventType::MARIA_WRITE_ROWS_COMPRESSED_V1) == 0
            || n(EventType::MARIA_UPDATE_ROWS_COMPRESSED_V1) == 0)
    {
        errs.push(format!("{server}: MariaDB's events {seen:?}"));
    }
}

#[test]
fn captured_binlogs() {
    let w = Arc::new(load_workload());
    assert!(!w.tables.is_empty() && !w.want.is_empty());
    let mut errs = Vec::new();
    for server in CAPTURED {
        let d = w.decode_file(server, &captured(server), &mut errs);
        check_events(server, &d.events, &mut errs);
        w.check(server, &d.rows, &mut errs);
    }
    assert!(errs.is_empty(), "{}", errs.join("\n"));
}
