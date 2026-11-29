//! The PostgreSQL client against PostgreSQL 13 to 17 (I184; fit's `test/sync/postgres_test.go`,
//! its client parts): authentication with each sslmode and channel binding mode, every common
//! type through the extended protocol, COPY of a million rows, the replication commands and a
//! cancelled query. `tests/sync/postgres.sh` starts the servers and runs it with:
//!
//! - `AKIT_SYNC_POSTGRES`: the servers, `13=127.0.0.1:29333,14=...`;
//! - `AKIT_SYNC_POSTGRES_PASSWORD`: the password of the user (`AKIT_SYNC_POSTGRES_USER`,
//!   `akit` by default), whose database is `akit`;
//! - `AKIT_SYNC_POSTGRES_CA`: the CA every server's certificate chains to;
//! - `AKIT_SYNC_POSTGRES_COPY_ROWS`: the rows the COPY test writes, a million by default.
//!
//! Without them each test says why and passes, unless `AKIT_SYNC_INTEROP=required`. Every wait
//! is bounded: each wait for a server by the connection's timeout, each loop by a deadline.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    missing_docs
)]

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use akio::tls::RootCerts;
use akit_sync::{Ctx, Date, Time, Value};
use akit_sync_net::Net;
use akit_sync_postgres::wire::{
    ChannelBinding, Config, Conn, Error, INFINITY, Lsn, OID_INT4, ReplicationMessage, SlotOptions,
    Snapshot, SslMode, StandbyStatus, TlsOptions, quote_literal,
};

/// One server of `AKIT_SYNC_POSTGRES`.
#[derive(Clone)]
struct Server {
    version: String,
    addr: String,
    roots: RootCerts,
}

fn net() -> Net {
    static NET: OnceLock<Net> = OnceLock::new();
    NET.get_or_init(|| Net::own().unwrap()).clone()
}

/// The servers, or `None` (the test skipping) when none are given.
fn servers(test: &str) -> Option<Vec<Server>> {
    let list = std::env::var("AKIT_SYNC_POSTGRES").unwrap_or_default();
    if list.is_empty() {
        assert!(
            std::env::var("AKIT_SYNC_INTEROP").as_deref() != Ok("required"),
            "AKIT_SYNC_POSTGRES is not set"
        );
        eprintln!(
            "{test}: skipped, no PostgreSQL: AKIT_SYNC_POSTGRES is not set (tests/sync/postgres.sh sets it)"
        );
        return None;
    }
    let ca = std::env::var("AKIT_SYNC_POSTGRES_CA").expect("AKIT_SYNC_POSTGRES_CA is not set");
    let pem = std::fs::read(&ca).unwrap_or_else(|e| panic!("{ca}: {e}"));
    let mut roots = RootCerts::empty();
    assert!(
        matches!(roots.add_pem(&pem), Ok(n) if n > 0),
        "no certificate in {ca}"
    );
    Some(
        list.split(',')
            .map(|kv| {
                let (v, addr) = kv.split_once('=').unwrap_or(("", kv));
                Server {
                    version: v.to_owned(),
                    addr: addr.to_owned(),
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
                    .name(format!("{test}-pg{}", srv.version))
                    .spawn_scoped(s, move || f(srv))
                    .unwrap()
            })
            .collect();
        let mut failed = Vec::new();
        for (h, srv) in hs.into_iter().zip(&list) {
            if h.join().is_err() {
                failed.push(srv.version.clone());
            }
        }
        assert!(
            failed.is_empty(),
            "{test} failed against PostgreSQL {failed:?}"
        );
    });
}

impl Server {
    fn config(&self) -> Config {
        Config {
            address: self.addr.clone(),
            user: std::env::var("AKIT_SYNC_POSTGRES_USER").unwrap_or_else(|_| "akit".into()),
            password: std::env::var("AKIT_SYNC_POSTGRES_PASSWORD").unwrap_or_default(),
            database: "akit".into(),
            tls: TlsOptions {
                roots: Some(self.roots.clone()),
                ..TlsOptions::default()
            },
            // A hang guard on every wait.
            timeout: Duration::from_secs(120),
            ..Config::default()
        }
    }

    fn connect(&self, edit: impl FnOnce(&mut Config)) -> Conn {
        let mut c = self.config();
        edit(&mut c);
        Conn::connect(&net(), &Ctx::new(), c).unwrap_or_else(|e| panic!("pg{}: {e}", self.version))
    }
}

fn exec(c: &mut Conn, sql: &str, args: &[Value]) -> String {
    c.exec(sql, args).unwrap_or_else(|e| panic!("{sql}: {e}"))
}

/// The single row of `sql`.
fn one(c: &mut Conn, sql: &str, args: &[Value]) -> Vec<Value> {
    let mut rows = c.query(sql, args).unwrap_or_else(|e| panic!("{sql}: {e}"));
    let mut out = None;
    while rows.next_row() {
        assert!(out.is_none(), "{sql}: more than one row");
        out = Some(rows.values().to_vec());
    }
    rows.close().unwrap_or_else(|e| panic!("{sql}: {e}"));
    out.unwrap_or_else(|| panic!("{sql}: no row"))
}

fn code(e: &Error) -> &str {
    e.server().map_or("", |s| s.code.as_str())
}

/// The instant of a wall clock at `offset` seconds east of UTC.
fn time_at(ymd: (i64, u32, u32), hms: (i64, i64, i64), nanos: u32, offset: i32) -> Time {
    let days = akit_observe::time::days_from_civil(ymd.0, ymd.1, ymd.2);
    Time {
        secs: days * 86_400 + hms.0 * 3600 + hms.1 * 60 + hms.2 - i64::from(offset),
        nanos,
        offset,
    }
}

#[test]
fn postgres_auth() {
    each("postgres_auth", |s| {
        let mut c = s.connect(|_| {});
        assert!(
            c.tls().is_some() && c.channel_bound(),
            "verify-full with SCRAM-SHA-256-PLUS expected"
        );
        let major = c.server_version() / 10_000;
        assert_eq!(major.to_string(), s.version);
        let got = one(
            &mut c,
            "SELECT current_setting('server_version_num')::int / 10000",
            &[],
        );
        assert_eq!(got[0], Value::Int(i64::from(major)));
        let got = one(
            &mut c,
            "SELECT ssl FROM pg_stat_ssl WHERE pid = pg_backend_pid()",
            &[],
        );
        assert_eq!(got[0], Value::Bool(true));

        let c = s.connect(|c| c.channel_binding = ChannelBinding::Require);
        assert!(c.channel_bound(), "channel binding required and not used");
        let mut c = s.connect(|c| c.channel_binding = ChannelBinding::Disable);
        assert!(
            !c.channel_bound() && c.tls().is_some(),
            "channel binding disabled and used"
        );
        one(&mut c, "SELECT 1", &[]);
        let mut c = s.connect(|c| c.ssl_mode = SslMode::Disable);
        assert!(
            !c.channel_bound() && c.tls().is_none(),
            "TLS disabled and used"
        );
        one(&mut c, "SELECT 1", &[]);
        let mut c = s.connect(|c| c.ssl_mode = SslMode::Require);
        assert!(c.tls().is_some());
        one(&mut c, "SELECT 1", &[]);
        let mut c = s.connect(|c| {
            c.ssl_mode = SslMode::VerifyCa;
            "not-the-server.example".clone_into(&mut c.tls.server_name);
        });
        one(&mut c, "SELECT 1", &[]);

        let connect = |c: Config| Conn::connect(&net(), &Ctx::new(), c);
        let mut cfg = s.config();
        "not-the-server.example".clone_into(&mut cfg.tls.server_name);
        let e = connect(cfg).unwrap_err();
        assert!(
            matches!(e, Error::Tls(_)),
            "verify-full accepted a wrong name: {e}"
        );
        let mut cfg = s.config();
        cfg.tls.roots = Some(RootCerts::empty());
        cfg.ssl_mode = SslMode::VerifyCa;
        assert!(connect(cfg).is_err(), "verify-ca accepted an unknown CA");
        for mode in [SslMode::Disable, SslMode::VerifyFull] {
            let mut cfg = s.config();
            cfg.ssl_mode = mode;
            "wrong".clone_into(&mut cfg.password);
            let e = connect(cfg).unwrap_err();
            assert_eq!(code(&e), "28P01", "{mode:?}: a wrong password: {e}");
        }
    });
}

#[test]
fn postgres_types() {
    each("postgres_types", |s| {
        let mut c = s.connect(|_| {});
        exec(
            &mut c,
            "CREATE TEMP TABLE types (
                id int PRIMARY KEY, b bool, i2 int2, i4 int4, i8 int8, f4 float4, f8 float8, n numeric(20,5),
                t text, vc varchar(10), bp char(3), by bytea, d date, ts timestamp, tz timestamptz,
                j json, jb jsonb, u uuid, ai int4[], at text[], an numeric[], af float8[], au uuid[], ad date[],
                a2 int8[], ae int4[], iv interval, tm time, ip inet, nan float8, tsi timestamp, big text, o oid, nm name)",
            &[],
        );
        let big = "0123456789".repeat(100_000);
        let bj = vec![0u8, 1, 2, 0xfe, 0xff];
        let tz = time_at((2024, 2, 29), (13, 14, 15), 123_456_000, 8 * 3600);
        let ts = time_at((1999, 12, 31), (23, 59, 59), 999_999_000, 0);
        let date = |y, m, d| {
            Value::Date(Date {
                year: y,
                month: m,
                day: d,
            })
        };
        let st = |x: &str| Value::String(x.into());
        let uuid = "a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11";
        let text = "héllo, 世界 \"'\\\t\n";
        let ints = |v: &[i64]| Value::Array(v.iter().map(|&i| Value::Int(i)).collect());
        let args = vec![
            Value::Int(1),
            Value::Bool(true),
            Value::Int(-32768),
            Value::Int(i64::from(i32::MAX)),
            Value::Int(i64::MIN),
            Value::Float(1.5),
            Value::Float(std::f64::consts::PI),
            Value::Decimal("-12345678901234.12345".into()),
            st(text),
            st("abc"),
            st("ab"),
            Value::Bytes(bj.clone()),
            date(2024, 2, 29),
            Value::Time(ts),
            Value::Time(tz),
            Value::Json(r#"{"a": [1, 2]}"#.into()),
            Value::Json(r#"{"b":1,"a":"x"}"#.into()),
            st(uuid),
            ints(&[1, 2, 3]),
            Value::Array(vec![st("x"), Value::Null, st(r#"y,"z""#)]),
            Value::Array(vec![
                Value::Decimal("1.5".into()),
                Value::Decimal("-2".into()),
            ]),
            Value::Array(vec![Value::Float(1.25), Value::Float(f64::INFINITY)]),
            Value::Array(vec![st(uuid)]),
            Value::Array(vec![date(2000, 1, 1)]),
            Value::Array(vec![ints(&[1, 2]), ints(&[3, 4])]),
            Value::Array(vec![]),
            st("90 seconds"),
            st("13:14:15.5"),
            st("10.0.0.1/8"),
            Value::Float(f64::NAN),
            st(INFINITY),
            st(&big),
            Value::Uint(4_000_000_000),
            st("a_name"),
        ];
        let marks: Vec<String> = (1..=args.len()).map(|i| format!("${i}")).collect();
        let insert = format!("INSERT INTO types VALUES ({})", marks.join(","));
        assert_eq!(exec(&mut c, &insert, &args), "INSERT 0 1");
        let mut nulls = vec![Value::Int(2)];
        nulls.resize(args.len(), Value::Null);
        exec(&mut c, &insert, &nulls);

        let got = one(
            &mut c,
            "SELECT * FROM types WHERE id = $1",
            &[Value::Int(1)],
        );
        let want = vec![
            Value::Int(1),
            Value::Bool(true),
            Value::Int(-32768),
            Value::Int(i64::from(i32::MAX)),
            Value::Int(i64::MIN),
            Value::Float(1.5),
            Value::Float(std::f64::consts::PI),
            Value::Decimal("-12345678901234.12345".into()),
            st(text),
            st("abc"),
            st("ab "),
            Value::Bytes(bj),
            date(2024, 2, 29),
            Value::Time(ts),
            Value::Time(Time::utc(tz.secs, tz.nanos)),
            Value::Json(r#"{"a": [1, 2]}"#.into()),
            Value::Json(r#"{"a": "x", "b": 1}"#.into()),
            st(uuid),
            ints(&[1, 2, 3]),
            Value::Array(vec![st("x"), Value::Null, st(r#"y,"z""#)]),
            Value::Array(vec![
                Value::Decimal("1.5".into()),
                Value::Decimal("-2".into()),
            ]),
            Value::Array(vec![Value::Float(1.25), Value::Float(f64::INFINITY)]),
            Value::Array(vec![st(uuid)]),
            Value::Array(vec![date(2000, 1, 1)]),
            Value::Array(vec![ints(&[1, 2]), ints(&[3, 4])]),
            Value::Array(vec![]),
            st("00:01:30"),
            st("13:14:15.5"),
            st("10.0.0.1/8"),
            Value::Float(f64::NAN),
            st(INFINITY),
            st(&big),
            Value::Int(4_000_000_000),
            st("a_name"),
        ];
        assert_eq!(got.len(), want.len());
        for (i, (g, w)) in got.iter().zip(&want).enumerate() {
            if let (Value::Float(a), Value::Float(b)) = (g, w) {
                if a.is_nan() && b.is_nan() {
                    continue;
                }
            }
            assert_eq!(g, w, "column {i}");
        }
        let got = one(&mut c, "SELECT * FROM types WHERE id = 2", &[]);
        for (i, v) in got.iter().enumerate().skip(1) {
            assert!(v.is_null(), "column {i} of the NULL row: {v:?}");
        }

        // A named statement, run twice, then closed.
        let stmt = c
            .prepare("by_id", "SELECT i8, t FROM types WHERE id = $1")
            .unwrap();
        assert_eq!(stmt.params(), [OID_INT4]);
        assert_eq!(stmt.fields().len(), 2);
        for id in [1, 2] {
            let mut rows = c.query_stmt(&stmt, &[Value::Int(id)]).unwrap();
            let mut n = 0;
            while rows.next_row() {
                n += 1;
            }
            rows.close().unwrap();
            assert_eq!((n, rows.tag()), (1, "SELECT 1"));
        }
        c.close_stmt(&stmt).unwrap();

        // Errors leave the connection usable, and the transaction's state is followed.
        let e = c
            .exec("INSERT INTO types (id) VALUES ($1)", &[Value::Int(1)])
            .unwrap_err();
        assert_eq!(code(&e), "23505", "{e}");
        assert!(!e.server().unwrap().constraint.is_empty());
        let e = c.query("SELEC 1", &[]).map(|_| ()).unwrap_err();
        assert_eq!(code(&e), "42601", "{e}");
        let e = c
            .query("SELECT $1::int", &[st("x")])
            .map(|_| ())
            .unwrap_err();
        assert_eq!(code(&e), "22P02", "{e}");
        exec(&mut c, "BEGIN", &[]);
        assert_eq!(c.tx_status(), b'T');
        let _ = c.exec("SELECT 1/0", &[]);
        assert_eq!(c.tx_status(), b'E');
        exec(&mut c, "ROLLBACK", &[]);
        assert_eq!(c.tx_status(), b'I');
        let res = c
            .simple_query(
                "SELECT 1 AS a; SELECT 'x' AS b, NULL AS c; SET application_name = 'akit-test'",
            )
            .unwrap();
        assert_eq!(res.len(), 3);
        assert_eq!(res[0].rows[0][0].as_deref(), Some(&b"1"[..]));
        assert_eq!(res[1].rows[0][1], None);
        assert_eq!(res[2].tag, "SET");
        assert_eq!(c.parameter_status("application_name"), "akit-test");
    });
}

#[test]
fn postgres_copy() {
    let n: i64 = std::env::var("AKIT_SYNC_POSTGRES_COPY_ROWS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1_000_000);
    each("postgres_copy", |s| {
        let mut c = s.connect(|_| {});
        exec(
            &mut c,
            "CREATE TEMP TABLE c (id int8, name text, v float8, b bytea, t timestamptz)",
            &[],
        );
        let at = time_at((2024, 1, 1), (0, 0, 0), 0, 0);
        {
            let mut w = c.copy_in("COPY c FROM STDIN").unwrap();
            for i in 0..n {
                let name = if i % 1000 == 0 {
                    Value::Null
                } else {
                    Value::String(format!("row\t{i}"))
                };
                let t = Time::utc(at.secs + i, 0);
                w.write_row(&[
                    Value::Int(i),
                    name,
                    Value::Float(i as f64 / 4.0),
                    Value::Bytes(vec![i as u8, b'\\']),
                    Value::Time(t),
                ])
                .unwrap();
            }
            assert_eq!(w.close().unwrap(), n);
        }
        let got = one(
            &mut c,
            "SELECT count(*), sum(id)::text, count(name), sum(v)::text,
                count(*) FILTER (WHERE b = decode(lpad(to_hex(id % 256), 2, '0') || '5c', 'hex')),
                count(*) FILTER (WHERE t = $1::timestamptz + id * interval '1 second') FROM c",
            &[Value::Time(at)],
        );
        let sum = n * (n - 1) / 2;
        let want = vec![
            Value::Int(n),
            Value::String(sum.to_string()),
            Value::Int(n - (n + 999) / 1000),
            Value::String(format!("{}", sum as f64 / 4.0)),
            Value::Int(n),
            Value::Int(n),
        ];
        assert_eq!(got, want);
        let got = one(&mut c, "SELECT name FROM c WHERE id = 7", &[]);
        assert_eq!(got[0], Value::String("row\t7".into()));

        // COPY TO gives the rows back.
        let mut out = Vec::new();
        let m = c
            .copy_to(
                "COPY (SELECT id, name FROM c WHERE id < 3 ORDER BY id) TO STDOUT",
                &mut out,
            )
            .unwrap();
        assert_eq!(m, 3);
        assert_eq!(out, b"0\t\\N\n1\trow\\t1\n2\trow\\t2\n");

        // An aborted copy writes nothing, and the connection goes on; so does one the server
        // refuses.
        {
            let mut w = c.copy_in("COPY c (id) FROM STDIN").unwrap();
            w.write_row(&[Value::Int(-1)]).unwrap();
            w.abort("changed my mind").unwrap();
        }
        assert!(
            c.copy_from("COPY c (id) FROM STDIN", &mut &b"1\nnot a number\n"[..])
                .is_err(),
            "bad data copied"
        );
        let got = one(
            &mut c,
            "SELECT count(*) FROM c WHERE id < 0 OR id >= $1",
            &[Value::Int(n)],
        );
        assert_eq!(got[0], Value::Int(0), "rows from the failed copies");
    });
}

/// The replication connection's commands, as I185 and I186 use them: a slot exporting a
/// snapshot that another connection reads in, then the slot's stream from its consistent point,
/// and a standby status update moving its `confirmed_flush_lsn`.
#[test]
fn postgres_replication() {
    each("postgres_replication", |s| {
        let mut c = s.connect(|_| {});
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let suffix = format!("{}_{nanos}", s.version);
        let (table, publication, slot) = (
            format!("rep_{suffix}"),
            format!("pub_{suffix}"),
            format!("slot_{suffix}"),
        );
        exec(
            &mut c,
            &format!("CREATE TABLE {table} (id int PRIMARY KEY, v text)"),
            &[],
        );
        exec(
            &mut c,
            &format!("INSERT INTO {table} SELECT g, 'before' FROM generate_series(1, 10) g"),
            &[],
        );
        exec(
            &mut c,
            &format!("CREATE PUBLICATION {publication} FOR TABLE {table}"),
            &[],
        );
        // Dropped whatever happens below.
        struct Cleanup<'a>(&'a Server, String, String, String);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                let connect = |repl| {
                    let mut cfg = self.0.config();
                    cfg.replication = repl;
                    Conn::connect(&net(), &Ctx::new(), cfg)
                };
                if let Ok(mut r) = connect(true) {
                    let _ = r.drop_replication_slot(&self.3, true);
                }
                if let Ok(mut c) = connect(false) {
                    let _ = c.exec(&format!("DROP PUBLICATION IF EXISTS {}", self.2), &[]);
                    let _ = c.exec(&format!("DROP TABLE IF EXISTS {}", self.1), &[]);
                }
            }
        }
        let _cleanup = Cleanup(s, table.clone(), publication.clone(), slot.clone());

        let mut r = s.connect(|c| c.replication = true);
        let sys = r.identify_system().unwrap();
        assert_eq!(sys.db_name, "akit");
        assert_eq!(sys.timeline, 1);
        assert!(
            sys.xlog_pos != Lsn(0) && !sys.system_id.is_empty(),
            "{sys:?}"
        );
        let sl = r
            .create_replication_slot(
                &slot,
                &SlotOptions {
                    snapshot: Snapshot::Export,
                    ..SlotOptions::default()
                },
            )
            .unwrap();
        assert_eq!(sl.name, slot);
        assert_eq!(sl.plugin, "pgoutput");
        assert!(
            !sl.snapshot_name.is_empty() && sl.consistent_point >= sys.xlog_pos,
            "{sl:?}"
        );

        // Rows written after the slot are not in its snapshot; they come in the stream.
        exec(
            &mut c,
            &format!("INSERT INTO {table} VALUES (11, 'after'), (12, 'after')"),
            &[],
        );
        exec(
            &mut c,
            &format!("UPDATE {table} SET v = 'changed' WHERE id = 1"),
            &[],
        );
        let mut snap = s.connect(|_| {});
        exec(&mut snap, "BEGIN ISOLATION LEVEL REPEATABLE READ", &[]);
        exec(
            &mut snap,
            &format!(
                "SET TRANSACTION SNAPSHOT {}",
                quote_literal(&sl.snapshot_name)
            ),
            &[],
        );
        let got = one(
            &mut snap,
            &format!("SELECT count(*), count(*) FILTER (WHERE v = 'before') FROM {table}"),
            &[],
        );
        assert_eq!(got, vec![Value::Int(10), Value::Int(10)], "the snapshot");
        exec(&mut snap, "COMMIT", &[]);

        let proto = if r.server_version() >= 140_000 {
            "2"
        } else {
            "1"
        };
        r.start_replication(
            &slot,
            sl.consistent_point,
            &[
                ("proto_version", proto),
                ("publication_names", &publication),
            ],
        )
        .unwrap();
        assert_eq!(r.simple_query("SELECT 1").unwrap_err(), Error::Busy);
        let mut kinds = Vec::new();
        let mut last = Lsn(0);
        let mut commits = 0;
        let deadline = Instant::now() + Duration::from_secs(120);
        while commits < 2 {
            assert!(
                Instant::now() < deadline,
                "the stream's changes did not come"
            );
            let reply = match r.receive_replication().unwrap() {
                ReplicationMessage::XLogData(x) => {
                    let k = *x.data.first().expect("empty XLogData");
                    kinds.push(k);
                    if k == b'C' {
                        commits += 1;
                    }
                    last = last.max(x.wal_start).max(x.server_end);
                    false
                }
                ReplicationMessage::Keepalive(k) => k.reply_requested,
            };
            if reply {
                r.send_standby_status(StandbyStatus {
                    write: last,
                    flush: sl.consistent_point,
                    apply: sl.consistent_point,
                    reply_requested: false,
                })
                .unwrap();
            }
        }
        let kinds = String::from_utf8(kinds).unwrap();
        assert!(
            kinds == "BRIICBUC" || kinds == "BRIICBRUC",
            "pgoutput messages {kinds:?}"
        );
        r.send_standby_status(StandbyStatus {
            write: last,
            flush: last,
            apply: last,
            reply_requested: true,
        })
        .unwrap();
        // The server answers a reply request with a keepalive; it has the status by then.
        loop {
            assert!(Instant::now() < deadline, "no keepalive");
            if matches!(
                r.receive_replication().unwrap(),
                ReplicationMessage::Keepalive(_)
            ) {
                break;
            }
        }
        r.end_replication().unwrap();
        let got = one(
            &mut c,
            "SELECT confirmed_flush_lsn::text FROM pg_replication_slots WHERE slot_name = $1",
            &[Value::String(slot.clone())],
        );
        assert_eq!(
            Lsn::parse(got[0].text()).unwrap(),
            last,
            "confirmed_flush_lsn"
        );
        r.identify_system().expect("a command after the stream");
        r.drop_replication_slot(&slot, false).unwrap();
        let got = one(
            &mut c,
            "SELECT count(*) FROM pg_replication_slots WHERE slot_name = $1",
            &[Value::String(slot.clone())],
        );
        assert_eq!(got[0], Value::Int(0), "the slot is still there");
        assert!(
            c.identify_system().is_err(),
            "a replication command on a normal connection"
        );
    });
}

/// A context that ends cancels the query on the server and breaks the connection.
#[test]
fn postgres_cancel() {
    each("postgres_cancel", |s| {
        let ctx = Ctx::new();
        let mut c = Conn::connect(&net(), &ctx, s.config()).unwrap();
        let pid = c.backend_pid();
        let stop = ctx.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            stop.cancel();
        });
        assert_eq!(
            c.exec("SELECT pg_sleep(600)", &[]).unwrap_err(),
            Error::Stopped
        );
        assert!(c.err().is_some());
        t.join().unwrap();
        let mut o = s.connect(|_| {});
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let got = one(
                &mut o,
                "SELECT count(*) FROM pg_stat_activity WHERE pid = $1 AND state = 'active'",
                &[Value::Int(i64::from(pid))],
            );
            if got[0] == Value::Int(0) {
                break;
            }
            assert!(Instant::now() < deadline, "the query was not cancelled");
            std::thread::sleep(Duration::from_millis(50));
        }
    });
}
