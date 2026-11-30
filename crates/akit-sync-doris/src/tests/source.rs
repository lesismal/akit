//! fit's `source_test.go` and `mini_test.go`: the source against a fake connection whose table
//! answers the source's queries, and akit-sync-mysql's client against a small MySQL server.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use akit_observe::Zone;
use akit_sync::{Ctx, Op, Record, Registry, Run, Source as _, Stopped, Time, Value};
use akit_sync_mysql::wire::{
    self, Column, DateTime, TYPE_DATETIME, TYPE_LONGLONG, TYPE_TINY, TYPE_VAR_STRING,
};
use akit_sync_net::Net;

use super::{env, lock, source_conf};
use crate::source::{QueryConn, WireConn};
use crate::values::{Cell, check_literal, literal, quote_name, truthy};
use crate::{DorisSource, append_json, go_float_g};

/// A row of the fake table: id, v, at (seconds) and del.
type Row = (i64, String, i64, i64);

type OnEmpty = Box<dyn FnMut(&mut Vec<Row>) + Send>;

#[derive(Default)]
struct TableState {
    rows: Vec<Row>,
    /// Raw rows, which `rows` is ignored for when set.
    raw: Option<Vec<Vec<Cell>>>,
    queries: Vec<String>,
    fail: Option<Box<dyn Fn(&str) -> Option<String> + Send>>,
    dials: usize,
    dial_err: Option<String>,
    /// Called once when a page's query finds no rows: it adds rows, or stops the run.
    on_empty: Option<OnEmpty>,
}

/// A table a fake connection answers the source's queries of (fit's `fakeTable`): rows of id
/// (BIGINT), v (VARCHAR), at (DATETIME) and del (TINYINT), ordered by at then id; it reads the
/// bounds of a page's WHERE back from the query.
#[derive(Clone, Default)]
struct FakeTable(Arc<Mutex<TableState>>);

fn cols() -> Vec<Column> {
    let c = |name: &str, typ: u8, collation: u16| Column {
        name: name.into(),
        typ,
        collation,
        ..Column::default()
    };
    vec![
        c("id", TYPE_LONGLONG, 63),
        c("v", TYPE_VAR_STRING, 45),
        c("at", TYPE_DATETIME, 63),
        c("del", TYPE_TINY, 63),
    ]
}

fn dt(secs: i64) -> DateTime {
    DateTime::from_unix(secs, 0, &Zone::utc())
}

/// The seconds of a `DATETIME`'s text.
fn parse_dt(s: &str) -> i64 {
    let n = |a: usize, b: usize| s[a..b].parse::<i64>().unwrap();
    let days = akit_observe::time::days_from_civil(
        n(0, 4),
        u32::try_from(n(5, 7)).unwrap(),
        u32::try_from(n(8, 10)).unwrap(),
    );
    days * 86_400 + n(11, 13) * 3600 + n(14, 16) * 60 + n(17, 19)
}

impl FakeTable {
    fn add(&self, id: i64, v: &str, at: i64, del: bool) {
        lock(&self.0).rows.push((id, v.into(), at, i64::from(del)));
    }

    fn queries(&self) -> Vec<String> {
        lock(&self.0).queries.clone()
    }

    fn source(&self, params: &str) -> DorisSource {
        let mut p = String::from(r#""username": "root""#);
        if !params.contains(r#""table""#) {
            p.push_str(r#", "table": "shop.orders""#);
        }
        if !params.contains(r#""key""#) {
            p.push_str(r#", "key": ["id"]"#);
        }
        if !params.is_empty() {
            p.push_str(", ");
            p.push_str(params);
        }
        let c = source_conf(&format!("{{{p}}}")).unwrap();
        let t = self.clone();
        DorisSource::with_dialer(
            &c,
            Box::new(move |_: &Ctx| {
                let mut g = lock(&t.0);
                g.dials += 1;
                if let Some(e) = &g.dial_err {
                    return Err(e.clone());
                }
                Ok(Box::new(t.clone()) as Box<dyn QueryConn>)
            }),
        )
    }
}

fn after_of(q: &str) -> Option<(i64, Option<i64>)> {
    let i = q.find("(`at` > '")? + 9;
    let j = i + q[i..].find('\'')?;
    let at = parse_dt(&q[i..j]);
    let id = q.find("AND `id` > ").map(|k| {
        let rest = &q[k + 11..];
        let end = rest.find(')').unwrap();
        rest[..end].parse::<i64>().unwrap()
    });
    Some((at, id))
}

impl QueryConn for FakeTable {
    fn query_all(&mut self, q: &str) -> Result<(Vec<Column>, Vec<Vec<Cell>>), String> {
        let mut g = lock(&self.0);
        g.queries.push(q.to_owned());
        if let Some(f) = &g.fail {
            if let Some(e) = f(q) {
                return Err(e);
            }
        }
        let cols = cols();
        if let Some(raw) = &g.raw {
            return Ok((cols, raw.clone()));
        }
        let mut rows = g.rows.clone();
        rows.sort_by_key(|r| (r.2, r.0));
        if q.starts_with("SELECT MAX(") {
            let c = vec![cols[2].clone()];
            return Ok(match rows.last() {
                None => (c, vec![vec![Cell::Null]]),
                Some(r) => (c, vec![vec![Cell::DateTime(dt(r.2))]]),
            });
        }
        if q.starts_with("SELECT 1") || q.ends_with("LIMIT 0") {
            return Ok((Vec::new(), Vec::new()));
        }
        let limit: usize = q
            .rsplit("LIMIT ")
            .next()
            .and_then(|n| n.parse().ok())
            .unwrap_or(rows.len());
        let mut out = Vec::new();
        for r in &rows {
            if let Some((at, id)) = after_of(q) {
                if r.2 < at {
                    continue;
                }
                if r.2 == at {
                    match id {
                        None => continue,
                        Some(id) if r.0 <= id => continue,
                        _ => {}
                    }
                }
            } else if let Some(k) = q.find("WHERE (`id` > ") {
                let rest = &q[k + 14..];
                let id: i64 = rest[..rest.find(')').unwrap()].parse().unwrap();
                if r.0 <= id {
                    continue;
                }
            }
            out.push(vec![
                Cell::Int(r.0),
                Cell::Bytes(r.1.clone().into_bytes()),
                Cell::DateTime(dt(r.2)),
                Cell::Int(r.3),
            ]);
            if out.len() == limit {
                break;
            }
        }
        if out.is_empty() {
            if let Some(mut f) = g.on_empty.take() {
                f(&mut g.rows);
            }
        }
        Ok((cols, out))
    }
}

/// Runs `src` until it has emitted `n` records (0: all), or ends (fit's `collect`): the
/// records, and the run's error unless the emit stopped it.
fn collect(
    src: &DorisSource,
    ctx: &Ctx,
    from: Option<&str>,
    once: bool,
    n: usize,
) -> (Vec<Record>, Result<(), String>) {
    let got = Mutex::new(Vec::new());
    let emit = |r: Record| {
        let mut g = lock(&got);
        g.push(r);
        if g.len() == n { Err(Stopped) } else { Ok(()) }
    };
    let res = src.run(ctx, &Run::new(from.map(str::to_owned), once, "p", &emit));
    let got = got.into_inner().unwrap();
    let res = if n > 0 && got.len() == n { Ok(()) } else { res };
    (got, res)
}

fn ids(recs: &[Record]) -> String {
    recs.iter()
        .map(|r| {
            let id = r.key.get("id").map_or(-1, Value::as_int);
            format!("{}:{id}", r.op.unwrap())
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// fit's `TestSourceResumes`: read by the cursor in pages, stopped, resumed from a record's
/// position with no gap or repeat; rows written since polled, a delete among them; a run ended
/// by its `Ctx` while it polls.
#[test]
fn source_resumes() {
    let f = FakeTable::default();
    for i in 0..20 {
        f.add(i, "v", i / 4, false);
    }
    let s = f.source(r#""cursor": "at", "deleted_column": "del", "page_rows": 3, "poll_interval": "10ms", "namespace": "orders""#);
    let (first, res) = collect(&s, &Ctx::new(), None, false, 9);
    res.unwrap();
    assert_eq!(first.len(), 9);
    assert_eq!(first[0].namespace, "orders");
    assert_eq!(first[0].source, "doris");
    assert_eq!(first[0].commit_time, Some(Time::utc(0, 0)));
    let (rest, res) = collect(&s, &Ctx::new(), first[8].position.as_deref(), true, 0);
    res.unwrap();
    assert_eq!(rest.len(), 11);
    let all: Vec<Record> = first.into_iter().chain(rest).collect();
    for (i, r) in all.iter().enumerate() {
        assert_eq!(r.key.get("id"), Some(&Value::Int(i as i64)), "record {i}");
    }
    assert_eq!(
        all[5].position.as_deref(),
        Some(r#"{"after":["'1970-01-01 00:00:01'","5"]}"#)
    );
    // Rows written once the source has caught up: it polls them up.
    lock(&f.0).on_empty = Some(Box::new(|rows| {
        rows.push((3, "gone".into(), 10, 1));
        rows.push((100, "new".into(), 10, 0));
    }));
    let (more, res) = collect(&s, &Ctx::new(), all[19].position.as_deref(), false, 2);
    res.unwrap();
    assert_eq!(ids(&more), "delete:3,insert:100");
    assert_eq!(more[0].before.get("v"), Some(&Value::String("gone".into())));
    assert!(more[0].after.is_null());
    // Ended by its Ctx while it polls.
    let ctx = Ctx::new();
    let c = ctx.clone();
    lock(&f.0).on_empty = Some(Box::new(move |_| c.cancel()));
    let (_, res) = collect(&s, &ctx, more[1].position.as_deref(), false, 0);
    assert_eq!(res, Err(Stopped.to_string()));
}

/// fit's `TestSourceKeyOnly`: read by the key alone, once, a query's rows.
#[test]
fn source_key_only() {
    let f = FakeTable::default();
    for i in 0..5 {
        f.add(i, "v", 0, false);
    }
    let s = f.source(
        r#""table": "", "query": "SELECT * FROM shop.orders WHERE v = 'v';", "page_rows": 2"#,
    );
    let (got, res) = collect(&s, &Ctx::new(), None, false, 0);
    res.unwrap();
    assert_eq!(ids(&got), "insert:0,insert:1,insert:2,insert:3,insert:4");
    assert_eq!(got[0].namespace, "doris");
    let q = f.queries();
    assert_eq!(
        q[0],
        "SELECT * FROM (SELECT * FROM shop.orders WHERE v = 'v') AS `__fit` ORDER BY `id` LIMIT 2"
    );
    assert!(q[1].contains("WHERE (`id` > 1)"), "{}", q[1]);
    assert_eq!(got[2].position.as_deref(), Some(r#"{"after":["2"]}"#));
}

/// fit's `TestSourceSnapshotNever`: it starts past the greatest cursor value.
#[test]
fn source_snapshot_never() {
    let f = FakeTable::default();
    f.add(1, "old", 5, false);
    let s = f.source(r#""cursor": "at", "snapshot": "never", "poll_interval": "5ms""#);
    lock(&f.0).on_empty = Some(Box::new(|rows| rows.push((2, "new".into(), 6, 0))));
    let (got, res) = collect(&s, &Ctx::new(), None, false, 1);
    res.unwrap();
    assert_eq!(ids(&got), "insert:2");
    let empty = FakeTable::default();
    let s = empty.source(r#""cursor": "at", "snapshot": "never""#);
    let (got, res) = collect(&s, &Ctx::new(), None, true, 0);
    res.unwrap();
    assert!(got.is_empty());
}

/// fit's `TestSourceErrors`.
#[test]
fn source_errors() {
    let f = FakeTable::default();
    f.add(1, "v", 1, false);
    let s = f.source(r#""cursor": "at""#);
    for p in [
        "{",
        r#"{"after":["1","2","3"]}"#,
        r#"{"after":["1; DROP TABLE x"]}"#,
        r#"{"after":"x"}"#,
    ] {
        let (_, res) = collect(&s, &Ctx::new(), Some(p), true, 0);
        assert!(res.is_err(), "{p}: no error");
    }
    lock(&f.0).fail = Some(Box::new(|q| {
        q.starts_with("SELECT MAX").then(|| "max failed".to_owned())
    }));
    let never = f.source(r#""cursor": "at", "snapshot": "never""#);
    let (_, res) = collect(&never, &Ctx::new(), None, true, 0);
    assert!(res.unwrap_err().contains("max failed"));
    lock(&f.0).fail = Some(Box::new(|_| Some("query failed".to_owned())));
    let (_, res) = collect(&s, &Ctx::new(), None, true, 0);
    assert!(res.unwrap_err().contains("query failed"));
    assert!(
        s.test(&Ctx::new()).is_err(),
        "a failing query passed the test"
    );
    lock(&f.0).fail = Some(Box::new(|q| {
        q.ends_with("LIMIT 0").then(|| "no table".to_owned())
    }));
    assert_eq!(s.test(&Ctx::new()), Err("no table".to_owned()));
    lock(&f.0).fail = None;
    s.test(&Ctx::new()).unwrap();
    lock(&f.0).dial_err = Some("refused".into());
    let (_, res) = collect(&s, &Ctx::new(), None, true, 0);
    assert!(res.unwrap_err().contains("refused"));
    assert!(
        s.test(&Ctx::new()).is_err(),
        "a refused dial passed the test"
    );
    lock(&f.0).dial_err = None;
    // An emit's error ends the run.
    let emit = |_: Record| Err(Stopped);
    assert_eq!(
        s.run(&Ctx::new(), &Run::new(None, true, "p", &emit)),
        Err(Stopped.to_string())
    );
    // A row without the key's column, or with a null one.
    let bad = f.source(r#""key": ["nothing"]"#);
    let (_, res) = collect(&bad, &Ctx::new(), None, true, 0);
    assert!(res.unwrap_err().contains("no column nothing"));
    lock(&f.0).raw = Some(vec![vec![
        Cell::Null,
        Cell::Bytes(b"v".to_vec()),
        Cell::DateTime(dt(1)),
        Cell::Int(0),
    ]]);
    let (_, res) = collect(&s, &Ctx::new(), None, true, 0);
    assert!(res.unwrap_err().contains("null"));
    lock(&f.0).raw = Some(vec![vec![
        Cell::Int(1),
        Cell::Bytes(b"v".to_vec()),
        Cell::DateTime(dt(1)),
        Cell::Int(0),
        Cell::Int(9),
    ]]);
    let (_, res) = collect(&s, &Ctx::new(), None, true, 0);
    assert!(res.unwrap_err().contains("values for"));
    assert!(lock(&f.0).dials > 0);
}

/// fit's `TestSourceProvisionErrors`, those of its checks made when the source loads.
#[test]
fn source_load_errors() {
    let c = source_conf(
        r#"{"username": "u", "table": "t", "key": ["id"], "password_env": "AKIT_TEST_DORIS_EMPTY"}"#,
    )
    .unwrap();
    let err = DorisSource::with_env(&c, &Registry::standard(), &env).unwrap_err();
    assert!(err.contains("not set, or empty"), "{err}");
    let c = source_conf(
        r#"{"username": "u", "table": "t", "key": ["id"], "tls": true, "ca_file": "/nonexistent/ca.pem"}"#,
    )
    .unwrap();
    let err = DorisSource::with_env(&c, &Registry::standard(), &env).unwrap_err();
    assert!(err.contains("tls"), "{err}");
}

/// A MySQL server on loopback that logs a client in with `mysql_native_password`, answers
/// `SELECT 'row'` with two text rows and every other command OK (fit's `miniServer`); it stops
/// taking connections when dropped, and each connection ends when its client goes or idles.
struct Mini {
    addr: String,
    stop: Arc<std::sync::atomic::AtomicBool>,
}

impl Mini {
    fn new() -> Mini {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap().to_string();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let s = Arc::clone(&stop);
        std::thread::spawn(move || {
            for c in l.incoming() {
                if s.load(std::sync::atomic::Ordering::Acquire) {
                    return;
                }
                let Ok(c) = c else { return };
                std::thread::spawn(move || serve_mini(c));
            }
        });
        Mini { addr, stop }
    }
}

impl Drop for Mini {
    fn drop(&mut self) {
        // Ends the accept loop's wait.
        self.stop.store(true, std::sync::atomic::Ordering::Release);
        let _ = TcpStream::connect_timeout(&self.addr.parse().unwrap(), Duration::from_secs(1));
    }
}

fn serve_mini(mut c: TcpStream) {
    let _ = c.set_read_timeout(Some(Duration::from_secs(10)));
    let write = |c: &mut TcpStream, seq: u8, p: &[u8]| {
        let n = p.len();
        let mut b = vec![
            (n & 0xff) as u8,
            (n >> 8 & 0xff) as u8,
            (n >> 16 & 0xff) as u8,
            seq,
        ];
        b.extend_from_slice(p);
        let _ = c.write_all(&b);
    };
    let read = |c: &mut TcpStream| -> Option<Vec<u8>> {
        let mut h = [0u8; 4];
        c.read_exact(&mut h).ok()?;
        let n = usize::from(h[0]) | usize::from(h[1]) << 8 | usize::from(h[2]) << 16;
        let mut b = vec![0; n];
        c.read_exact(&mut b).ok()?;
        Some(b)
    };
    let caps: u32 = 1 | 1 << 2 | 1 << 9 | 1 << 13 | 1 << 15 | 1 << 17 | 1 << 18 | 1 << 19 | 1 << 21;
    let scramble = b"abcdefghij0123456789";
    let mut g = vec![10u8];
    g.extend_from_slice(b"5.7.99-doris-mini");
    g.push(0);
    g.extend_from_slice(&7u32.to_le_bytes());
    g.extend_from_slice(&scramble[..8]);
    g.push(0);
    g.extend_from_slice(&((caps & 0xffff) as u16).to_le_bytes());
    g.push(45);
    g.extend_from_slice(&2u16.to_le_bytes());
    g.extend_from_slice(&((caps >> 16) as u16).to_le_bytes());
    g.push(21);
    g.extend_from_slice(&[0; 10]);
    g.extend_from_slice(&scramble[8..]);
    g.push(0);
    g.extend_from_slice(b"mysql_native_password");
    g.push(0);
    write(&mut c, 0, &g);
    if read(&mut c).is_none() {
        return;
    }
    let ok = [0u8, 0, 0, 2, 0, 0, 0];
    write(&mut c, 2, &ok);
    loop {
        let Some(p) = read(&mut c) else { return };
        if p.is_empty() || p[0] == 1 {
            return;
        }
        if p[0] == 3 && &p[1..] == b"SELECT 'row'" {
            let lenenc = |b: &mut Vec<u8>, v: &[u8]| {
                b.push(v.len() as u8);
                b.extend_from_slice(v);
            };
            let mut col = Vec::new();
            for v in [&b"def"[..], b"", b"", b"", b"c", b""] {
                lenenc(&mut col, v);
            }
            col.extend_from_slice(&[0x0c, 45, 0, 64, 0, 0, 0, 0xfd, 0, 0, 0, 0, 0]);
            let eof = [0xfeu8, 0, 0, 2, 0];
            write(&mut c, 1, &[1]);
            write(&mut c, 2, &col);
            write(&mut c, 3, &eof);
            let mut r = Vec::new();
            lenenc(&mut r, b"row");
            write(&mut c, 4, &r);
            let mut r = Vec::new();
            lenenc(&mut r, b"two");
            write(&mut c, 5, &r);
            write(&mut c, 6, &eof);
            continue;
        }
        write(&mut c, 1, &ok);
    }
}

/// fit's `TestWireConn`: the source's connection through akit-sync-mysql's client against a
/// small server; the source's test through it.
#[test]
fn wire_conn() {
    let m = Mini::new();
    let net = Net::own().unwrap();
    let ctx = Ctx::new();
    let cfg = wire::Config {
        address: m.addr.clone(),
        user: "u".into(),
        timeout: Duration::from_secs(30),
        ..wire::Config::default()
    };
    let mut c = WireConn(wire::Conn::dial(&net, cfg.clone(), &ctx).unwrap());
    let (cols, rows) = c.query_all("SELECT 'row'").unwrap();
    assert_eq!(cols.len(), 1);
    assert_eq!(
        rows,
        vec![
            vec![Cell::Bytes(b"row".to_vec())],
            vec![Cell::Bytes(b"two".to_vec())]
        ]
    );
    let _ = c.0.close();
    assert!(
        c.query_all("SELECT 'row'").is_err(),
        "a closed connection answered"
    );
    let mut none = cfg.clone();
    none.address = "127.0.0.1:1".into();
    assert!(wire::Conn::dial(&net, none, &ctx).is_err());
    let s = DorisSource::with_env(
        &source_conf(&format!(
            r#"{{"address": {:?}, "username": "u", "table": "t", "key": ["id"], "timeout": "30s"}}"#,
            m.addr
        ))
        .unwrap(),
        &Registry::standard(),
        &env,
    )
    .unwrap();
    s.test(&ctx).unwrap();
}

/// fit's `TestValues`: literals, their check, names, truthiness and JSON values.
#[test]
fn values() {
    let t = Time {
        secs: akit_observe::time::days_from_civil(2026, 1, 2) * 86_400 + 2 * 3600 + 4 * 60 + 5,
        nanos: 600_000,
        offset: 3600,
    };
    for (v, want) in [
        (Value::Bool(true), "TRUE"),
        (Value::Bool(false), "FALSE"),
        (Value::Int(-3), "-3"),
        (Value::Uint(3), "3"),
        (Value::Decimal("1.50".into()), "1.50"),
        (Value::Float(2.5), "2.5"),
        (Value::Time(t), "'2026-01-02 02:04:05.0006'"),
        (
            Value::Date(akit_sync::Date::new(2026, 1, 2)),
            "'2026-01-02'",
        ),
        (Value::String("it's \\ \0\n\r".into()), r"'it\'s \\ \0\n\r'"),
        (Value::Bytes(b"b".to_vec()), "'b'"),
    ] {
        let got = literal(&v).unwrap();
        assert_eq!(got, want, "{v:?}");
        assert!(check_literal(&got), "{got} does not check");
    }
    for v in [
        Value::Null,
        Value::Float(f64::NAN),
        Value::Array(Vec::new()),
    ] {
        assert!(literal(&v).is_err(), "{v:?}");
    }
    for s in ["", "'a", "'a'b'", r"'a\'", "1;", "x"] {
        assert!(!check_literal(s), "{s} checks");
    }
    assert_eq!(quote_name("a`b.c"), "`a``b`.`c`");
    assert_eq!(quote_name("t"), "`t`");
    for (v, want) in [
        (Value::Bool(true), true),
        (Value::Int(0), false),
        (Value::Uint(2), true),
        (Value::String("1".into()), true),
        (Value::String("true".into()), true),
        (Value::String("0".into()), false),
        (Value::Decimal("0.0".into()), false),
        (Value::Null, false),
    ] {
        assert_eq!(truthy(&v), want, "{v:?}");
    }
    let mut b = String::new();
    append_json(&mut b, &Value::Float(1.0), &Zone::utc()).unwrap();
    assert_eq!(b, "1");
    let mut b = String::new();
    append_json(
        &mut b,
        &Value::Date(akit_sync::Date::new(2026, 1, 2)),
        &Zone::utc(),
    )
    .unwrap();
    assert_eq!(b, "\"2026-01-02\"");
    // Go's strconv.FormatFloat(f, 'g', -1, 64).
    for (f, want) in [
        (1.5, "1.5"),
        (100_000.0, "100000"),
        (1_000_000.0, "1e+06"),
        (123_456_789.0, "1.23456789e+08"),
        (0.0001, "0.0001"),
        (0.00001, "1e-05"),
        (-2.5e-7, "-2.5e-07"),
        (1e21, "1e+21"),
        (0.0, "0"),
    ] {
        assert_eq!(go_float_g(f), want, "{f}");
    }
}

/// fit's `syncmysql.WireValue`: each type as the mysql source reads it.
#[test]
fn wire_values() {
    use akit_sync_mysql::wire::{
        TYPE_BIT, TYPE_DATE, TYPE_JSON, TYPE_NEWDECIMAL, TYPE_TIME, TYPE_YEAR,
    };
    let col = |typ: u8, collation: u16, decimals: u8| Column {
        typ,
        collation,
        decimals,
        ..Column::default()
    };
    let w = crate::wire_value;
    assert_eq!(
        w(&col(TYPE_YEAR, 63, 0), &Cell::Uint(2026)),
        Value::Int(2026)
    );
    assert_eq!(
        w(&col(TYPE_TINY, 63, 0), &Cell::Float(1.1)),
        Value::Float(1.1)
    );
    assert_eq!(
        w(
            &col(TYPE_TIME, 63, 3),
            &Cell::Time(-(3_723_000_000 + 456_789))
        ),
        Value::String("-01:02:03.456".into())
    );
    let d = DateTime {
        year: 2026,
        month: 3,
        day: 4,
        ..DateTime::default()
    };
    assert_eq!(
        w(&col(TYPE_DATE, 63, 0), &Cell::DateTime(d)),
        Value::Date(akit_sync::Date::new(2026, 3, 4))
    );
    assert_eq!(
        w(&col(TYPE_DATE, 63, 0), &Cell::DateTime(DateTime::default())),
        Value::String("0000-00-00".into())
    );
    assert_eq!(
        w(
            &col(TYPE_DATETIME, 63, 2),
            &Cell::DateTime(DateTime {
                microsecond: 120_000,
                ..DateTime::default()
            })
        ),
        Value::String("0000-00-00 00:00:00.12".into())
    );
    assert_eq!(
        w(&col(TYPE_DATETIME, 63, 0), &Cell::DateTime(dt(86_400))),
        Value::Time(Time::utc(86_400, 0))
    );
    assert_eq!(
        w(&col(TYPE_NEWDECIMAL, 63, 2), &Cell::Bytes(b"1.50".to_vec())),
        Value::Decimal("1.50".into())
    );
    assert_eq!(
        w(&col(TYPE_JSON, 63, 0), &Cell::Bytes(b"{}".to_vec())),
        Value::Json("{}".into())
    );
    assert_eq!(
        w(&col(TYPE_BIT, 63, 0), &Cell::Bytes(vec![1, 2])),
        Value::Uint(258)
    );
    assert_eq!(
        w(&col(TYPE_VAR_STRING, 63, 0), &Cell::Bytes(vec![0xff])),
        Value::Bytes(vec![0xff])
    );
    assert_eq!(
        w(&col(TYPE_VAR_STRING, 45, 0), &Cell::Bytes(b"s".to_vec())),
        Value::String("s".into())
    );
    assert_eq!(w(&col(TYPE_LONGLONG, 63, 0), &Cell::Null), Value::Null);
    let _ = Op::Insert;
}
