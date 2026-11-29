//! The MySQL client against MySQL 5.7, 8.0 and 8.4 and MariaDB 10.11 and 11 (I179; fit's
//! `test/sync/mysql_test.go` and `mysql_literal_test.go`, the client's parts): each password
//! plugin, TLS, every column type through a prepared statement and a text query, multi-row
//! inserts as parameters and as literals, transactions, a connection killed mid-result, the
//! timeouts, and the replica's commands. `tests/sync/mysql.sh` starts the servers and runs it
//! with:
//!
//! - `AKIT_SYNC_MYSQL`: the servers, `mysql57=127.0.0.1:29210,mysql80=...`;
//! - `AKIT_SYNC_MYSQL_PASSWORD`: root's password;
//! - `AKIT_SYNC_MYSQL_CA`: the CA every server's certificate chains to.
//!
//! Without them each test says why and passes, unless `AKIT_SYNC_INTEROP=required`. Every wait
//! is bounded: each wait for a server by the connection's timeout, each loop by a deadline.
//!
//! Where akit differs from fit: RSA-OAEP waits for akio's A329, so the full authentication
//! without TLS fails naming it; MySQL 5.7's image offers TLS only with RSA and DHE key exchange,
//! which akio-tls has not, so on 5.7 TLS fails with a TLS error and the rest runs in the clear.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::type_complexity,
    missing_docs
)]

use std::sync::OnceLock;
use std::time::{Duration, Instant, UNIX_EPOCH};

use akio::tls::{ClientConfig, RootCerts};
use akit_observe::Zone;
use akit_sync::Ctx;
use akit_sync_mysql::wire::{
    COM_BINLOG_DUMP, COM_BINLOG_DUMP_GTID, COM_REGISTER_SLAVE, Column, Config, Conn, DateTime,
    Error, Param, Rows, TYPE_JSON, Value, parse_public_key,
};
use akit_sync_net::Net;

/// One server of `AKIT_SYNC_MYSQL`.
#[derive(Clone)]
struct Server {
    name: String,
    addr: String,
    password: String,
    roots: RootCerts,
}

fn net() -> Net {
    static NET: OnceLock<Net> = OnceLock::new();
    NET.get_or_init(|| Net::own().unwrap()).clone()
}

/// The servers, or `None` (the test skipping) when none are given.
fn servers(test: &str) -> Option<Vec<Server>> {
    let list = std::env::var("AKIT_SYNC_MYSQL").unwrap_or_default();
    if list.is_empty() {
        assert!(
            std::env::var("AKIT_SYNC_INTEROP").as_deref() != Ok("required"),
            "AKIT_SYNC_MYSQL is not set"
        );
        eprintln!(
            "{test}: skipped, no MySQL: AKIT_SYNC_MYSQL is not set (tests/sync/mysql.sh sets it)"
        );
        return None;
    }
    let ca = std::env::var("AKIT_SYNC_MYSQL_CA").expect("AKIT_SYNC_MYSQL_CA is not set");
    let pem = std::fs::read(&ca).unwrap_or_else(|e| panic!("{ca}: {e}"));
    let mut roots = RootCerts::empty();
    assert!(
        matches!(roots.add_pem(&pem), Ok(n) if n > 0),
        "no certificate in {ca}"
    );
    let password = std::env::var("AKIT_SYNC_MYSQL_PASSWORD").unwrap_or_default();
    Some(
        list.split(',')
            .map(|kv| {
                let (name, addr) = kv
                    .split_once('=')
                    .unwrap_or_else(|| panic!("AKIT_SYNC_MYSQL: {kv:?} is not name=host:port"));
                Server {
                    name: name.to_owned(),
                    addr: addr.to_owned(),
                    password: password.clone(),
                    roots: roots.clone(),
                }
            })
            .collect(),
    )
}

/// Runs `f` against every server, in parallel; a failure names its server.
fn each(test: &str, f: impl Fn(&Server) + Sync) {
    let Some(list) = servers(test) else { return };
    std::thread::scope(|s| {
        let hs: Vec<_> = list
            .iter()
            .map(|srv| {
                let f = &f;
                std::thread::Builder::new()
                    .name(format!("{test}-{}", srv.name))
                    .spawn_scoped(s, move || f(srv))
                    .unwrap()
            })
            .collect();
        let mut failed = Vec::new();
        for (h, srv) in hs.into_iter().zip(&list) {
            if h.join().is_err() {
                failed.push(srv.name.clone());
            }
        }
        assert!(failed.is_empty(), "{test} failed against {failed:?}");
    });
}

impl Server {
    /// MySQL 5.7, whose TLS akio-tls cannot speak (no `TLS_RSA_*` suites, no DHE).
    fn no_tls(&self) -> bool {
        self.name == "mysql57"
    }

    fn tls(&self) -> ClientConfig {
        ClientConfig::builder()
            .roots(self.roots.clone())
            .build()
            .unwrap()
    }

    fn config(&self, user: &str, password: &str) -> Config {
        Config {
            address: self.addr.clone(),
            user: user.to_owned(),
            password: password.to_owned(),
            // A hang guard on every wait.
            timeout: Duration::from_secs(120),
            ..Config::default()
        }
    }

    /// A config with TLS, but on 5.7.
    fn secure(&self, user: &str, password: &str) -> Config {
        let mut c = self.config(user, password);
        if !self.no_tls() {
            c.tls = Some(self.tls());
        }
        c
    }

    fn dial(&self, cfg: Config) -> Conn {
        let user = cfg.user.clone();
        Conn::dial(&net(), cfg, &Ctx::new())
            .unwrap_or_else(|e| panic!("{}: dial as {user}: {e}", self.name))
    }

    /// Root, over TLS but on 5.7.
    fn root(&self) -> Conn {
        let c = self.dial(self.secure("root", &self.password));
        assert_eq!(c.is_tls(), !self.no_tls(), "{}: TLS", self.name);
        c
    }
}

fn exec(c: &mut Conn, sql: &str, args: &[Param<'_>]) -> akit_sync_mysql::wire::ExecResult {
    c.exec(sql, args)
        .unwrap_or_else(|e| panic!("{}: {e}", sql.get(..sql.len().min(100)).unwrap_or(sql)))
}

/// A database of the test's own, the connection's default.
fn database(c: &mut Conn, name: &str) {
    exec(c, &format!("DROP DATABASE IF EXISTS {name}"), &[]);
    exec(
        c,
        &format!("CREATE DATABASE {name} CHARACTER SET utf8mb4"),
        &[],
    );
    c.use_database(name).unwrap();
}

fn is_mysql8(c: &Conn) -> bool {
    !c.is_mariadb() && !c.server_version().starts_with("5.")
}

/// A value read, owned, to compare.
#[derive(Debug, Clone, PartialEq)]
enum V {
    Null,
    Int(i64),
    Uint(u64),
    Float(f32),
    Double(f64),
    DateTime(DateTime),
    Time(i64),
    Bytes(Vec<u8>),
}

impl From<Value<'_>> for V {
    fn from(v: Value<'_>) -> V {
        match v {
            Value::Null => V::Null,
            Value::Int(v) => V::Int(v),
            Value::Uint(v) => V::Uint(v),
            Value::Float(v) => V::Float(v),
            Value::Double(v) => V::Double(v),
            Value::DateTime(v) => V::DateTime(v),
            Value::Time(v) => V::Time(v),
            Value::Bytes(v) => V::Bytes(v.to_vec()),
        }
    }
}

impl V {
    fn param(&self) -> Param<'_> {
        match self {
            V::Null => Param::Null,
            V::Int(v) => Param::Int(*v),
            V::Uint(v) => Param::Uint(*v),
            V::Float(v) => Param::Float(*v),
            V::Double(v) => Param::Double(*v),
            V::DateTime(v) => Param::DateTime(*v),
            V::Time(v) => Param::Time(*v),
            V::Bytes(v) => Param::Bytes(v),
        }
    }
}

fn b(s: &str) -> V {
    V::Bytes(s.as_bytes().to_vec())
}

/// Reads every row left of the current result set.
fn read_all(rows: &mut Rows<'_>) -> Vec<Vec<V>> {
    let mut out = Vec::new();
    while rows.next_row().unwrap() {
        out.push(rows.values().map(V::from).collect());
    }
    out
}

/// The rows of `sql`.
fn select(c: &mut Conn, sql: &str, args: &[Param<'_>]) -> Vec<Vec<V>> {
    let mut rows = c.query(sql, args).unwrap_or_else(|e| panic!("{sql}: {e}"));
    let out = read_all(&mut rows);
    rows.close().unwrap_or_else(|e| panic!("{sql}: {e}"));
    out
}

#[test]
fn mysql_authentication() {
    each("mysql_authentication", |s| {
        let mut root = s.root();
        if s.no_tls() {
            // akio-tls has none of the suites 5.7's image offers: a TLS error, not a hang.
            let e = Conn::dial(
                &net(),
                Config {
                    tls: Some(s.tls()),
                    ..s.config("root", &s.password)
                },
                &Ctx::new(),
            )
            .unwrap_err();
            assert!(
                matches!(e.cause(), Error::Tls(_)),
                "{}: TLS to 5.7: {e}",
                s.name
            );
        }
        const PW: &str = "pässword-1!";
        let mut users = vec![("akit_native", "mysql_native_password")];
        if !root.is_mariadb() {
            users.push(("akit_sha256", "sha256_password"));
        }
        if is_mysql8(&root) {
            users.push(("akit_sha2", "caching_sha2_password"));
        }
        for (name, plugin) in &users {
            exec(&mut root, &format!("DROP USER IF EXISTS {name}"), &[]);
            let sql = if root.is_mariadb() {
                format!("CREATE USER {name} IDENTIFIED BY '{PW}'")
            } else {
                format!("CREATE USER {name} IDENTIFIED WITH {plugin} BY '{PW}'")
            };
            exec(&mut root, &sql, &[]);
        }
        let mut pub_text = Vec::new();
        if !root.is_mariadb() {
            for q in [
                "SHOW STATUS LIKE 'Caching_sha2_password_rsa_public_key'",
                "SHOW STATUS LIKE 'Rsa_public_key'",
            ] {
                if pub_text.is_empty() {
                    if let Ok(rows) = root.query(q, &[]).map(|mut r| read_all(&mut r)) {
                        for r in rows {
                            if let V::Bytes(k) = &r[1] {
                                pub_text.clone_from(k);
                            }
                        }
                    }
                }
            }
        }
        let flush = |root: &mut Conn| {
            exec(root, "FLUSH PRIVILEGES", &[]);
        };
        let check = |cfg: Config, name: &str| {
            let mut c = s.dial(cfg);
            let r = select(&mut c, "SELECT CURRENT_USER()", &[]);
            let V::Bytes(u) = &r[0][0] else {
                panic!("CURRENT_USER() is {r:?}")
            };
            assert!(
                u.starts_with(format!("{name}@").as_bytes()),
                "{}: CURRENT_USER() is {:?}",
                s.name,
                String::from_utf8_lossy(u)
            );
            c.close().unwrap();
        };
        let dial = |cfg: Config| Conn::dial(&net(), cfg, &Ctx::new());
        for (name, plugin) in &users {
            eprintln!("{}: {name}", s.name);
            flush(&mut root);
            if !s.no_tls() {
                // Over TLS: caching_sha2_password's full authentication, then its fast path
                // from the cache.
                check(s.secure(name, PW), name);
                check(s.secure(name, PW), name);
            }
            if *plugin == "mysql_native_password" {
                check(s.config(name, PW), name);
            } else {
                // Without TLS: the server's key, retrieved or given, needs RSA-OAEP (A329).
                flush(&mut root);
                let e = dial(s.config(name, PW)).unwrap_err();
                assert!(
                    e.to_string().contains("server_public_key"),
                    "{}: {name}: no TLS and no key: {e}",
                    s.name
                );
                let e = dial(Config {
                    allow_public_key_retrieval: true,
                    ..s.config(name, PW)
                })
                .unwrap_err();
                assert!(e.to_string().contains("A329"), "{}: {name}: {e}", s.name);
                let key = parse_public_key(&pub_text)
                    .unwrap_or_else(|e| panic!("{}: the server's key: {e}", s.name));
                let e = dial(Config {
                    server_public_key: Some(key),
                    ..s.config(name, PW)
                })
                .unwrap_err();
                assert!(e.to_string().contains("A329"), "{}: {name}: {e}", s.name);
                if *plugin == "caching_sha2_password" {
                    // The fast path needs neither, once TLS has filled the cache.
                    check(s.secure(name, PW), name);
                    check(s.config(name, PW), name);
                }
            }
            if s.no_tls() && *plugin != "mysql_native_password" {
                // Without TLS the client stops before the server can refuse it (A329).
                continue;
            }
            let e = dial(s.secure(name, "wrong")).unwrap_err();
            assert_eq!(
                e.server().map(|x| x.code),
                Some(1045),
                "{}: {name}: a wrong password: {e}",
                s.name
            );
        }
        if !s.no_tls() {
            // TLS verified: a CA that is not the server's.
            let bad = ClientConfig::builder()
                .roots(RootCerts::empty())
                .build()
                .unwrap();
            assert!(
                dial(Config {
                    tls: Some(bad),
                    ..s.config("root", &s.password)
                })
                .is_err(),
                "{}: a server certificate from an unknown CA was accepted",
                s.name
            );
        }
        root.close().unwrap();
    });
}

/// The table every column type round-trips through.
const TYPES: &str = "CREATE TABLE types (
	id INT PRIMARY KEY,
	ti TINYINT, tiu TINYINT UNSIGNED, si SMALLINT, siu SMALLINT UNSIGNED,
	mi MEDIUMINT, miu MEDIUMINT UNSIGNED, i INT, iu INT UNSIGNED, bi BIGINT, biu BIGINT UNSIGNED,
	f FLOAT, d DOUBLE, de DECIMAL(65,30), bt BIT(64), b1 BOOL,
	c CHAR(10), vc VARCHAR(100), bn BINARY(4), vb VARBINARY(300),
	tt TINYTEXT, t TEXT, mt MEDIUMTEXT, lt LONGTEXT,
	tb TINYBLOB, bl BLOB, mb MEDIUMBLOB, lb LONGBLOB,
	e ENUM('a','b','c'), st SET('x','y','z'),
	dt DATE, dtm DATETIME(6), dt0 DATETIME, ts TIMESTAMP(6) NULL, tm TIME(6), y YEAR,
	j JSON, g GEOMETRY
)";

const COLUMNS: [&str; 38] = [
    "id", "ti", "tiu", "si", "siu", "mi", "miu", "i", "iu", "bi", "biu", "f", "d", "de", "bt",
    "b1", "c", "vc", "bn", "vb", "tt", "t", "mt", "lt", "tb", "bl", "mb", "lb", "e", "st", "dt",
    "dtm", "dt0", "ts", "tm", "y", "j", "g",
];

fn col(name: &str) -> usize {
    COLUMNS.iter().position(|c| *c == name).unwrap()
}

fn seq(n: usize) -> V {
    V::Bytes((0..n).map(|i| (i * 7) as u8).collect())
}

fn dt(y: u16, mo: u8, d: u8, h: u8, mi: u8, s: u8, us: u32) -> DateTime {
    DateTime {
        year: y,
        month: mo,
        day: d,
        hour: h,
        minute: mi,
        second: s,
        microsecond: us,
    }
}

/// The rows of `types`: extremes, nulls and zeros.
fn type_rows(big: usize) -> Vec<Vec<V>> {
    let point = V::Bytes(vec![
        0, 0, 0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xf0, 0x3f, 0, 0, 0, 0, 0, 0, 0, 0x40,
    ]);
    let full = vec![
        V::Int(1),
        V::Int(-128),
        V::Uint(255),
        V::Int(-32768),
        V::Uint(65535),
        V::Int(-8_388_608),
        V::Uint(16_777_215),
        V::Int(i64::from(i32::MIN)),
        V::Uint(u64::from(u32::MAX)),
        V::Int(i64::MIN),
        V::Uint(u64::MAX),
        V::Float(-1.5),
        V::Double(-1.25e-300),
        b("-12345678901234567890123456789012345.123456789012345678901234567890"),
        V::Bytes(vec![0x80, 0, 0, 0, 0, 0, 0, 1]),
        V::Int(1),
        b("abc"),
        b("héllo, 世界 😀"),
        V::Bytes(vec![0, 1, 2, 3]),
        seq(300),
        b("tiny"),
        b(&"text ".repeat(1000)),
        b(&"m".repeat(70000)),
        b(&"long ".repeat(100)),
        seq(255),
        seq(65535),
        seq(70000),
        seq(big),
        b("b"),
        b("x,z"),
        V::DateTime(dt(2026, 11, 8, 0, 0, 0, 0)),
        V::DateTime(dt(9999, 12, 31, 23, 59, 59, 999_999)),
        V::DateTime(dt(1000, 1, 1, 1, 2, 3, 0)),
        V::DateTime(dt(2038, 1, 19, 3, 14, 7, 123_456)),
        V::Time(-((((838 * 60) + 59) * 60 + 58) * 1_000_000 + 999_999)),
        V::Int(2155),
        b(r#"{"a": [1, 2.5, "x", null, true], "b": {"c": "d"}}"#),
        point.clone(),
    ];
    let mut nulls = vec![V::Null; full.len()];
    nulls[0] = V::Int(2);
    let e = || b("");
    let zeros = vec![
        V::Int(3),
        V::Int(0),
        V::Uint(0),
        V::Int(0),
        V::Uint(0),
        V::Int(0),
        V::Uint(0),
        V::Int(0),
        V::Uint(0),
        V::Int(0),
        V::Uint(0),
        V::Float(0.0),
        V::Double(0.0),
        b("0.000000000000000000000000000000"),
        V::Bytes(vec![0; 8]),
        V::Int(0),
        e(),
        e(),
        V::Bytes(vec![0; 4]),
        e(),
        e(),
        e(),
        e(),
        e(),
        e(),
        e(),
        e(),
        e(),
        e(),
        e(),
        V::DateTime(DateTime::default()),
        V::DateTime(DateTime::default()),
        V::DateTime(DateTime::default()),
        V::DateTime(DateTime::default()),
        V::Time(0),
        V::Int(0),
        b("[]"),
        point,
    ];
    vec![full, nulls, zeros]
}

/// Whether a value read is the one written: JSON by its meaning, since servers rewrite it
/// (compared without its spaces, the documents here having none in their strings).
fn same(c: &Column, want: &V, got: &V) -> bool {
    if c.typ == TYPE_JSON || c.name == "j" {
        let squeeze = |v: &V| match v {
            V::Bytes(b) => Some(
                b.iter()
                    .copied()
                    .filter(|c| !c.is_ascii_whitespace())
                    .collect::<Vec<u8>>(),
            ),
            _ => None,
        };
        return squeeze(want) == squeeze(got);
    }
    want == got
}

fn params(r: &[V]) -> Vec<Param<'_>> {
    r.iter().map(V::param).collect()
}

#[test]
fn mysql_types_round_trip() {
    each("mysql_types_round_trip", |s| {
        let mut c = s.root();
        database(&mut c, "akit_types");
        exec(&mut c, "SET time_zone = '+00:00', sql_mode = ''", &[]);
        exec(&mut c, TYPES, &[]);
        // A LONGBLOB past one packet (16 MiB), each way.
        let rows = type_rows(17 << 20);
        for r in &rows {
            c.insert_rows("INSERT INTO types VALUES", &[params(r)], "")
                .unwrap_or_else(|e| panic!("{}: insert: {e}", s.name));
        }
        let check = |rs: &mut Rows<'_>, how: &str| {
            let cols = rs.columns().to_vec();
            let got = read_all(rs);
            assert_eq!(got.len(), rows.len(), "{}: {how}: rows", s.name);
            let mut bad = Vec::new();
            for (n, (g, w)) in got.iter().zip(&rows).enumerate() {
                for (i, col) in cols.iter().enumerate() {
                    if !same(col, &w[i], &g[i]) {
                        bad.push(format!(
                            "row {n}, {} (type 0x{:x}): got {:.100}, want {:.100}",
                            col.name,
                            col.typ,
                            format!("{:?}", g[i]),
                            format!("{:?}", w[i])
                        ));
                    }
                }
            }
            assert!(bad.is_empty(), "{}: {how}: {bad:#?}", s.name);
        };
        let mut st = c
            .prepare("SELECT * FROM types WHERE id >= ? ORDER BY id")
            .unwrap();
        {
            let mut rs = st.query(&mut c, &[Param::Int(0)]).unwrap();
            check(&mut rs, "binary");
            rs.close().unwrap();
        }
        let cols = {
            let mut rs = c.query("SELECT * FROM types ORDER BY id", &[]).unwrap();
            let cols = rs.columns().to_vec();
            check(&mut rs, "text");
            rs.close().unwrap();
            cols
        };
        // Each value as a parameter finds its row.
        for (i, col) in cols.iter().enumerate() {
            // FLOAT compares as a double, a BIT with a string as a number; JSON and geometry
            // not by =.
            if matches!(col.name.as_str(), "f" | "j" | "g" | "bt") {
                continue;
            }
            let q = format!("SELECT id FROM types WHERE {} = ?", col.name);
            let got = select(&mut c, &q, &[rows[0][i].param()]);
            assert_eq!(
                got.first().map(|r| r[0].clone()),
                Some(V::Int(1)),
                "{}: {q} with {:.60}",
                s.name,
                format!("{:?}", rows[0][i])
            );
        }
        st.close(&mut c).unwrap();
        // SystemTime parameters are DATETIME in the configured zone (UTC).
        let at = UNIX_EPOCH + Duration::new(1_794_141_045, 123_456_789); // 2026-11-08 12:30:45 UTC
        let got = select(
            &mut c,
            "SELECT CAST(? AS DATETIME(6)), ? + INTERVAL 0 SECOND",
            &[Param::SystemTime(at), Param::Bool(true)],
        );
        let V::DateTime(d) = got[0][0] else {
            panic!("{}: SystemTime read as {:?}", s.name, got[0][0])
        };
        assert_eq!(
            d.to_unix(&Zone::utc()),
            (1_794_141_045, 123_456),
            "{}: {d}",
            s.name
        );
        c.close().unwrap();
    });
}

#[test]
fn mysql_text_inserts_match_prepared() {
    each("mysql_text_inserts_match_prepared", |s| {
        let mut c = s.root();
        database(&mut c, "akit_literals");
        let mut rows = type_rows(17 << 20);
        let all: Vec<u8> = (0..=255u8).collect();
        let mut tricky = vec![V::Null; COLUMNS.len()];
        tricky[0] = V::Int(4);
        tricky[col("f")] = V::Float(0.1);
        tricky[col("d")] = V::Double(0.1);
        tricky[col("c")] = b("a'\\\"%_\n");
        tricky[col("vc")] = b("\0\x1a\r\n'\"\\ \\' '' é😀 \\%\\_");
        tricky[col("vb")] = V::Bytes(all.clone());
        tricky[col("t")] = b(&r#"\'""#.repeat(1000));
        tricky[col("bl")] = V::Bytes(all);
        tricky[col("j")] = b(r#"{"q": "it's \"x\" \\ y", "u": "é😀\u0000"}"#);
        tricky[col("de")] = b("-0.000000000000000000000000000001");
        rows.push(tricky);
        let mut floats = vec![V::Null; COLUMNS.len()];
        floats[0] = V::Int(5);
        floats[col("f")] = V::Float(f32::MAX);
        floats[col("d")] = V::Double(-f64::MAX);
        floats[col("bi")] = V::Int(i64::MAX);
        floats[col("b1")] = V::Int(1);
        rows.push(floats);
        for mode in [
            "",
            "NO_BACKSLASH_ESCAPES",
            "STRICT_ALL_TABLES",
            "STRICT_ALL_TABLES,NO_BACKSLASH_ESCAPES",
        ] {
            exec(
                &mut c,
                &format!("SET time_zone = '+00:00', sql_mode = '{mode}'"),
                &[],
            );
            let mut rows = rows.clone();
            if mode.contains("STRICT") {
                // The zeros' row, whose empty ENUM strict mode refuses either way.
                rows.remove(2);
            }
            for table in ["types", "types2"] {
                exec(&mut c, &format!("DROP TABLE IF EXISTS {table}"), &[]);
                exec(
                    &mut c,
                    &TYPES.replacen("CREATE TABLE types", &format!("CREATE TABLE {table}"), 1),
                    &[],
                );
            }
            for r in &rows {
                c.insert_rows("INSERT INTO types VALUES", &[params(r)], "")
                    .unwrap_or_else(|e| {
                        panic!("{}: {mode}: parameters, row {:?}: {e}", s.name, r[0])
                    });
            }
            // Every row in one call, which the large one splits.
            let ps: Vec<Vec<Param<'_>>> = rows.iter().map(|r| params(r)).collect();
            c.insert_rows_text("INSERT INTO types2 VALUES", &ps, "")
                .unwrap_or_else(|e| panic!("{}: {mode}: literals: {e}", s.name));
            let a = select(&mut c, "SELECT * FROM types ORDER BY id", &[]);
            let bb = select(&mut c, "SELECT * FROM types2 ORDER BY id", &[]);
            assert_eq!(
                (a.len(), bb.len()),
                (rows.len(), rows.len()),
                "{}: {mode}",
                s.name
            );
            for (x, y) in a.iter().zip(&bb) {
                for (j, (u, v)) in x.iter().zip(y).enumerate() {
                    assert_eq!(
                        u, v,
                        "{}: {mode}: row {:?} column {}: as parameters, as literals",
                        s.name, x[0], COLUMNS[j]
                    );
                }
            }
        }
        c.close().unwrap();
    });
}

#[test]
fn mysql_queries_and_transactions() {
    each("mysql_queries_and_transactions", |s| {
        let mut c = s.root();
        database(&mut c, "akit_queries");
        exec(
            &mut c,
            "CREATE TABLE kv (k INT PRIMARY KEY, v VARCHAR(20), n INT NOT NULL DEFAULT 0) ENGINE=InnoDB",
            &[],
        );
        // An error the server answers leaves the connection usable.
        let e = c.exec("SELECT * FROM missing", &[]).unwrap_err();
        let se = e.server().unwrap_or_else(|| panic!("a missing table: {e}"));
        assert_eq!((se.code, se.state.as_str()), (1146, "42S02"));
        let e = c
            .query("SELECT ? FROM missing", &[Param::Int(1)])
            .map(|_| ())
            .unwrap_err();
        assert!(e.server().is_some(), "a missing table, prepared: {e}");
        c.ping().unwrap();

        // Many rows past the placeholder limit, in several statements, then again as upserts.
        let vs: Vec<String> = (0..40_000).map(|i| format!("v{i}")).collect();
        let rows: Vec<Vec<Param<'_>>> = vs
            .iter()
            .enumerate()
            .map(|(i, v)| vec![Param::Int(i as i64), Param::Str(v)])
            .collect();
        let res = c
            .insert_rows("INSERT INTO kv (k, v) VALUES", &rows, "")
            .unwrap();
        assert_eq!(res.affected_rows, 40_000);
        let res = c
            .insert_rows(
                "INSERT INTO kv (k, v) VALUES",
                &rows[..100],
                "ON DUPLICATE KEY UPDATE n = n + 1",
            )
            .unwrap();
        assert_eq!(res.affected_rows, 200, "upserts");
        let count = |c: &mut Conn| match select(c, "SELECT COUNT(*), SUM(n) FROM kv", &[])[0][0] {
            V::Int(n) => n,
            ref v => panic!("COUNT(*) is {v:?}"),
        };
        assert_eq!(count(&mut c), 40_000);

        // Transactions.
        c.begin_transaction().unwrap();
        assert!(c.in_transaction(), "not in a transaction after begin");
        exec(
            &mut c,
            "INSERT INTO kv (k, v) VALUES (?, ?)",
            &[Param::Int(-1), "rolled back".into()],
        );
        c.rollback().unwrap();
        assert!(!c.in_transaction());
        assert_eq!(count(&mut c), 40_000, "the rollback kept the row");
        c.begin_transaction().unwrap();
        let res = exec(
            &mut c,
            "INSERT INTO kv (k, v) VALUES (?, ?), (?, ?)",
            &[Param::Int(-1), "a".into(), Param::Int(-2), "b".into()],
        );
        assert_eq!(res.affected_rows, 2);
        c.commit().unwrap();
        assert_eq!(count(&mut c), 40_002);

        // Several result sets from a procedure, and rows left unread.
        exec(
            &mut c,
            "CREATE PROCEDURE p() BEGIN SELECT 1 AS a; SELECT k, v FROM kv WHERE k < 0 ORDER BY k; END",
            &[],
        );
        {
            let mut r = c.query("CALL p()", &[]).unwrap();
            let mut sets = Vec::new();
            loop {
                let n = read_all(&mut r).len();
                if !r.columns().is_empty() {
                    sets.push(n);
                }
                if !r.next_result_set().unwrap() {
                    break;
                }
            }
            r.close().unwrap();
            assert_eq!(sets, [1, 2], "CALL p()");
        }
        // Rows dropped after one row are read to their end: the connection is free (fit's
        // ErrBusy is the borrow checker's here).
        {
            let mut r = c.query("SELECT * FROM kv", &[]).unwrap();
            assert!(r.next_row().unwrap());
        }
        exec(&mut c, "SELECT 1", &[]);
        // A statement executed many times.
        let mut st = c.prepare("SELECT v FROM kv WHERE k = ?").unwrap();
        for i in 0..100i64 {
            let mut r = st.query(&mut c, &[Param::Int(i)]).unwrap();
            let got = read_all(&mut r);
            r.close().unwrap();
            assert_eq!(got, [[b(&format!("v{i}"))]], "row {i}");
        }
        st.close(&mut c).unwrap();
        assert!(
            st.exec(&mut c, &[Param::Int(1)]).is_err(),
            "a closed statement ran"
        );
        c.close().unwrap();
    });
}

#[test]
fn mysql_closed_mid_result() {
    each("mysql_closed_mid_result", |s| {
        let mut c = s.root();
        database(&mut c, "akit_closed");
        exec(
            &mut c,
            "CREATE TABLE r (k INT PRIMARY KEY, v VARCHAR(200))",
            &[],
        );
        let x = "x".repeat(200);
        let rows: Vec<Vec<Param<'_>>> = (0..1000i64)
            .map(|i| vec![Param::Int(i), Param::Str(&x)])
            .collect();
        c.insert_rows("INSERT INTO r VALUES", &rows, "").unwrap();
        let mut killer = s.root();
        for prepared in [false, true] {
            // About 400 MB of rows, more than any buffer holds.
            let q = "SELECT a.v, b.v FROM r a, r b";
            let id = c.connection_id();
            {
                let mut r = if prepared {
                    c.query(&format!("{q} WHERE a.k >= ?"), &[Param::Int(0)])
                } else {
                    c.query(q, &[])
                }
                .unwrap();
                for _ in 0..10 {
                    assert!(r.next_row().unwrap(), "{}: a row", s.name);
                }
                exec(&mut killer, &format!("KILL {id}"), &[]);
                let deadline = Instant::now() + Duration::from_secs(300);
                let mut n = 0u64;
                let e = loop {
                    match r.next_row() {
                        Ok(true) => n += 1,
                        Ok(false) => panic!(
                            "{}: prepared {prepared}: the result ended without an error after {n} more rows",
                            s.name
                        ),
                        Err(e) => break e,
                    }
                    assert!(Instant::now() < deadline, "{}: rows still coming", s.name);
                };
                eprintln!(
                    "{}: prepared {prepared}: killed after {n} more rows: {e}",
                    s.name
                );
            }
            assert!(c.err().is_some(), "{}: the connection is usable", s.name);
            assert!(
                c.ping().is_err(),
                "{}: a ping on a killed connection",
                s.name
            );
            c = s.root();
            c.use_database("akit_closed").unwrap();
        }

        // Timeouts: the context's, and Config::timeout.
        let ctx = Ctx::new();
        let mut c = Conn::dial(&net(), s.secure("root", &s.password), &ctx).unwrap();
        let stop = ctx.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            stop.cancel();
        });
        let start = Instant::now();
        let e = c.exec("SELECT SLEEP(30)", &[]).unwrap_err();
        t.join().unwrap();
        assert_eq!(
            e.cause(),
            &Error::Stopped,
            "{}: a context's end: {e}",
            s.name
        );
        assert!(start.elapsed() < Duration::from_secs(20), "{}", s.name);
        let mut c = s.dial(Config {
            timeout: Duration::from_millis(300),
            ..s.secure("root", &s.password)
        });
        let e = c.exec("SELECT SLEEP(30)", &[]).unwrap_err();
        assert_eq!(e.cause(), &Error::TimedOut, "{}: the timeout: {e}", s.name);
        killer.close().unwrap();
    });
}

/// The binlog file and position now.
fn binlog_position(c: &mut Conn) -> (String, u64) {
    for q in [
        "SHOW BINARY LOG STATUS",
        "SHOW MASTER STATUS",
        "SHOW BINLOG STATUS",
    ] {
        let Ok(mut r) = c.query(q, &[]) else { continue };
        let rows = read_all(&mut r);
        drop(r);
        if let Some(row) = rows.first() {
            let file = match &row[0] {
                V::Bytes(f) => String::from_utf8_lossy(f).into_owned(),
                v => panic!("{q}: file {v:?}"),
            };
            let pos = match &row[1] {
                V::Uint(p) => *p,
                V::Int(p) => u64::try_from(*p).unwrap(),
                v => panic!("{q}: position {v:?}"),
            };
            return (file, pos);
        }
    }
    panic!("no binlog position: is the binlog on?")
}

/// Reads the stream to its end (`BINLOG_DUMP_NON_BLOCK`), and returns the events' types.
fn read_stream(c: &mut Conn, name: &str) -> Vec<u8> {
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut types = Vec::new();
    loop {
        match c.read_event() {
            Ok(ev) => {
                // The header: timestamp (4), type (1), server ID, size, next position, flags.
                assert!(ev.len() >= 19, "{name}: an event of {} bytes", ev.len());
                types.push(ev[4]);
            }
            Err(Error::Eof) => return types,
            Err(e) => panic!("{name}: an event: {e}"),
        }
        assert!(
            Instant::now() < deadline && types.len() < 10_000_000,
            "{name}: the stream does not end"
        );
    }
}

/// `COM_REGISTER_SLAVE`'s body for `server_id`.
fn register_body(server_id: u32) -> Vec<u8> {
    let mut b = server_id.to_le_bytes().to_vec();
    b.extend_from_slice(&[0, 0, 0]); // host, user, password: empty
    b.extend_from_slice(&0u16.to_le_bytes()); // port
    b.extend_from_slice(&0u32.to_le_bytes()); // rank
    b.extend_from_slice(&0u32.to_le_bytes()); // master ID
    b
}

/// A replica's connection: the checksum it takes, and MariaDB's capability.
fn replica(s: &Server, server_id: u32) -> Conn {
    let mut c = s.root();
    exec(
        &mut c,
        "SET @master_binlog_checksum = @@global.binlog_checksum",
        &[],
    );
    if c.is_mariadb() {
        exec(&mut c, "SET @mariadb_slave_capability = 4", &[]);
    }
    c.command(COM_REGISTER_SLAVE, &register_body(server_id))
        .unwrap_or_else(|e| panic!("{}: COM_REGISTER_SLAVE: {e}", s.name));
    c
}

const FORMAT_DESCRIPTION_EVENT: u8 = 15;
const QUERY_EVENT: u8 = 2;
const BINLOG_DUMP_NON_BLOCK: u16 = 1;
const BINLOG_THROUGH_GTID: u16 = 4;

#[test]
fn mysql_replica_commands() {
    each("mysql_replica_commands", |s| {
        let mut c = s.root();
        database(&mut c, "akit_replica");
        let (file, pos) = binlog_position(&mut c);
        exec(&mut c, "CREATE TABLE t (k INT PRIMARY KEY)", &[]);
        exec(&mut c, "INSERT INTO t VALUES (1), (2)", &[]);
        let server_id = 4000 + u32::from(s.addr.bytes().last().unwrap_or(0));

        // By file and position, from where the test began.
        let mut r = replica(s, server_id);
        let mut body = u32::try_from(pos).unwrap().to_le_bytes().to_vec();
        body.extend_from_slice(&BINLOG_DUMP_NON_BLOCK.to_le_bytes());
        body.extend_from_slice(&server_id.to_le_bytes());
        body.extend_from_slice(file.as_bytes());
        r.start_binlog(COM_BINLOG_DUMP, &body).unwrap();
        assert_eq!(
            r.ping().unwrap_err(),
            Error::Busy,
            "{}: a call on a stream",
            s.name
        );
        let types = read_stream(&mut r, &s.name);
        assert!(
            types.contains(&FORMAT_DESCRIPTION_EVENT) && types.contains(&QUERY_EVENT),
            "{}: events {types:?}",
            s.name
        );
        assert!(r.read_event().is_err(), "{}: past the end", s.name);
        r.close().unwrap();

        // By GTID (MySQL's): every transaction the server has, through the empty set.
        if !c.is_mariadb() {
            let mut r = replica(s, server_id + 1);
            let flags = BINLOG_DUMP_NON_BLOCK | BINLOG_THROUGH_GTID;
            let mut body = flags.to_le_bytes().to_vec();
            body.extend_from_slice(&(server_id + 1).to_le_bytes());
            body.extend_from_slice(&0u32.to_le_bytes()); // no file name
            body.extend_from_slice(&4u64.to_le_bytes()); // position
            body.extend_from_slice(&8u32.to_le_bytes()); // the GTID set's size
            body.extend_from_slice(&0u64.to_le_bytes()); // no SIDs
            r.start_binlog(COM_BINLOG_DUMP_GTID, &body).unwrap();
            let types = read_stream(&mut r, &s.name);
            assert!(
                types.contains(&FORMAT_DESCRIPTION_EVENT) && types.contains(&QUERY_EVENT),
                "{}: GTID: events {types:?}",
                s.name
            );
            r.close().unwrap();
        }

        // A position the server does not have: its error.
        let mut r = replica(s, server_id + 2);
        let mut body = 4u32.to_le_bytes().to_vec();
        body.extend_from_slice(&BINLOG_DUMP_NON_BLOCK.to_le_bytes());
        body.extend_from_slice(&(server_id + 2).to_le_bytes());
        body.extend_from_slice(b"akit-no-such-binlog.000001");
        r.start_binlog(COM_BINLOG_DUMP, &body).unwrap();
        let e = r.read_event().map(<[u8]>::len).unwrap_err();
        assert!(e.server().is_some(), "{}: a missing binlog: {e}", s.name);
        c.close().unwrap();
    });
}
