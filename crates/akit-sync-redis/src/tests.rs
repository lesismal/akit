//! fit's `sync/redis` and `sync/redis/wire` tests, ported: the wire's against a scripted
//! transport, the connectors' against the in-process server of [`crate::fake`].
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::type_complexity
)]

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use akit_config::sync::{SinkModule, Source as SourceConf};
use akit_sync::{Ctx, Field, Op, Record, Run, Sink, Source, Time, Value, WriteError};

use crate::client::{Client, Dialer, NetError, Options, Parse, Transport, args};
use crate::fake::Server;
use crate::resp::{self, Limits, Reply};
use crate::{RedisSink, RedisSource, parse_id};

// ---- The wire ------------------------------------------------------------------------------

type Answer = Arc<dyn Fn(&[String]) -> String + Send + Sync>;

/// A transport whose server answers each command with what `answer` says, raw.
struct Scripted {
    answer: Answer,
    sent: Arc<Mutex<Vec<Vec<String>>>>,
    inbuf: Vec<u8>,
    out: Vec<u8>,
}

impl Transport for Scripted {
    fn send(&mut self, b: Vec<u8>) -> Result<(), NetError> {
        self.inbuf.extend(b);
        while let Some((a, took)) = command(&self.inbuf) {
            self.inbuf.drain(..took);
            let a: Vec<String> = a
                .iter()
                .map(|x| String::from_utf8_lossy(x).into_owned())
                .collect();
            self.out.extend((self.answer)(&a).into_bytes());
            self.sent.lock().unwrap().push(a);
        }
        Ok(())
    }

    fn read(&mut self, ctx: &Ctx, _d: Instant, parse: &mut Parse<'_>) -> Result<Reply, NetError> {
        if ctx.is_done() {
            return Err(NetError::Stopped);
        }
        match parse(&self.out) {
            Ok(Some((v, took))) => {
                self.out.drain(..took);
                Ok(v)
            }
            Ok(None) => Err(NetError::Timeout),
            Err(e) => Err(NetError::Broken(e)),
        }
    }

    fn close(&mut self) {}
}

fn command(buf: &[u8]) -> Option<(Vec<Vec<u8>>, usize)> {
    let nl = |from: usize| {
        buf.get(from..)?
            .iter()
            .position(|b| *b == b'\n')
            .map(|p| from + p)
    };
    let e = nl(0)?;
    let n: usize = std::str::from_utf8(&buf[1..e - 1]).ok()?.parse().ok()?;
    let mut at = e + 1;
    let mut out = Vec::new();
    for _ in 0..n {
        let e = nl(at)?;
        let l: usize = std::str::from_utf8(&buf[at + 1..e - 1])
            .ok()?
            .parse()
            .ok()?;
        out.push(buf.get(e + 1..e + 1 + l)?.to_vec());
        at = e + 1 + l + 2;
    }
    Some((out, at))
}

fn scripted(
    answer: impl Fn(&[String]) -> String + Send + Sync + 'static,
) -> (Box<Scripted>, Arc<Mutex<Vec<Vec<String>>>>) {
    let sent = Arc::new(Mutex::new(Vec::new()));
    (
        Box::new(Scripted {
            answer: Arc::new(answer),
            sent: Arc::clone(&sent),
            inbuf: Vec::new(),
            out: Vec::new(),
        }),
        sent,
    )
}

fn soon() -> Instant {
    Instant::now() + Duration::from_secs(5)
}

fn client(t: Box<Scripted>, o: &Options) -> Client {
    Client::handshake(t, o, &Ctx::new(), soon()).unwrap()
}

/// A reply of every RESP3 type, an attribute before one and a push between two.
#[test]
fn replies() {
    let replies: &[(&str, &str)] = &[
        ("simple", "+OK\r\n"),
        ("error", "-WRONGTYPE Operation against a key\r\n"),
        ("int", ":-42\r\n"),
        ("bulk", "$5\r\nhe\r\nl\r\n"),
        ("nullbulk", "$-1\r\n"),
        ("nullarr", "*-1\r\n"),
        ("null", "_\r\n"),
        ("double", ",3.5\r\n"),
        ("inf", ",-inf\r\n"),
        ("bool", "#t\r\n"),
        ("big", "(3492890328409238509324850943850943825024385\r\n"),
        ("verbatim", "=15\r\ntxt:Some string\r\n"),
        ("blobErr", "!21\r\nSYNTAX invalid syntax\r\n"),
        ("map", "%2\r\n+a\r\n:1\r\n+b\r\n*2\r\n:2\r\n$1\r\nx\r\n"),
        ("set", "~2\r\n+a\r\n+b\r\n"),
        (
            "attr",
            "|1\r\n+key-popularity\r\n%1\r\n$1\r\na\r\n,0.19\r\n:7\r\n",
        ),
        ("push", ">3\r\n+invalidate\r\n*1\r\n+k\r\n_\r\n:8\r\n"),
    ];
    let table: Vec<(String, String)> = replies
        .iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect();
    let (t, _) = scripted(move |a| {
        if a[0] == "HELLO" {
            return "%1\r\n+proto\r\n:3\r\n".to_owned();
        }
        table.iter().find(|(k, _)| *k == a[1]).unwrap().1.clone()
    });
    let mut c = client(t, &Options::default());
    assert_eq!(c.protocol(), 3);
    let ctx = Ctx::new();
    let mut get = |name: &str| c.run(&ctx, soon(), &args(&["ECHO", name])).unwrap();
    assert_eq!(get("simple"), Reply::Simple("OK".into()));
    assert_eq!(
        get("error"),
        Reply::Error("WRONGTYPE Operation against a key".into())
    );
    assert_eq!(get("int"), Reply::Int(-42));
    assert_eq!(get("bulk"), Reply::Bulk(b"he\r\nl".to_vec()));
    assert_eq!(get("nullbulk"), Reply::Null);
    assert_eq!(get("nullarr"), Reply::Null);
    assert_eq!(get("null"), Reply::Null);
    assert_eq!(get("double"), Reply::Double("3.5".into(), 3.5));
    assert!(matches!(get("inf"), Reply::Double(_, f) if f == f64::NEG_INFINITY));
    assert_eq!(get("bool"), Reply::Bool(true));
    assert_eq!(
        get("big"),
        Reply::BigNumber("3492890328409238509324850943850943825024385".into())
    );
    assert_eq!(get("verbatim"), Reply::Verbatim(b"Some string".to_vec()));
    assert_eq!(get("blobErr"), Reply::Error("SYNTAX invalid syntax".into()));
    assert_eq!(
        get("map"),
        Reply::Map(vec![
            Reply::Simple("a".into()),
            Reply::Int(1),
            Reply::Simple("b".into()),
            Reply::Array(vec![Reply::Int(2), Reply::Bulk(b"x".to_vec())]),
        ])
    );
    assert_eq!(
        get("set"),
        Reply::Set(vec![Reply::Simple("a".into()), Reply::Simple("b".into())])
    );
    assert_eq!(get("attr"), Reply::Int(7));
    assert_eq!(get("push"), Reply::Int(8));
    assert_eq!(resp::code(get("error").error().unwrap()), "WRONGTYPE");
}

/// Commands sent at once, their replies read in order, an error among them.
#[test]
fn pipeline() {
    let (t, _) = scripted(|a| match a[0].as_str() {
        "HELLO" => "%0\r\n".to_owned(),
        "BAD" => "-ERR bad\r\n".to_owned(),
        _ => format!("${}\r\n{}\r\n", a[1].len(), a[1]),
    });
    let mut c = client(t, &Options::default());
    let z = "z".repeat(100_000);
    let vs = c
        .pipeline(
            &Ctx::new(),
            soon(),
            &[
                args(&["ECHO", "a"]),
                args(&["BAD"]),
                args(&["ECHO", ""]),
                args(&["ECHO", &z]),
            ],
        )
        .unwrap();
    assert_eq!(vs.len(), 4);
    assert_eq!(vs[0], Reply::Bulk(b"a".to_vec()));
    assert!(vs[1].error().is_some());
    assert_eq!(vs[2], Reply::Bulk(Vec::new()));
    assert_eq!(vs[3].text().unwrap().len(), 100_000);
}

/// `HELLO` in RESP3, `AUTH` in RESP2 when the server does not know `HELLO`, RESP2 when told; a
/// wrong password an error, not a fall back.
#[test]
fn handshake() {
    let o = |protocol| Options {
        username: "u".into(),
        password: "p".into(),
        db: 2,
        client_name: "n".into(),
        protocol,
        limits: Limits::default(),
    };
    for (name, protocol, know_hello, want, proto) in [
        (
            "resp3",
            0,
            true,
            vec!["HELLO 3 AUTH u p SETNAME n", "SELECT 2"],
            3,
        ),
        (
            "fallback",
            0,
            false,
            vec![
                "HELLO 3 AUTH u p SETNAME n",
                "AUTH u p",
                "CLIENT SETNAME n",
                "SELECT 2",
            ],
            2,
        ),
        (
            "resp2",
            2,
            true,
            vec!["AUTH u p", "CLIENT SETNAME n", "SELECT 2"],
            2,
        ),
    ] {
        let (t, sent) = scripted(move |a| {
            if a[0] == "HELLO" && !know_hello {
                return "-ERR unknown command 'HELLO', with args beginning with: '3'\r\n"
                    .to_owned();
            }
            if a[0] == "HELLO" {
                return "%1\r\n+proto\r\n:3\r\n".to_owned();
            }
            "+OK\r\n".to_owned()
        });
        let c = client(t, &o(protocol));
        assert_eq!(c.protocol(), proto, "{name}");
        let got: Vec<String> = sent.lock().unwrap().iter().map(|a| a.join(" ")).collect();
        assert_eq!(got, want, "{name}");
    }
    let (t, sent) = scripted(|_| {
        "-WRONGPASS invalid username-password pair or user is disabled.\r\n".to_owned()
    });
    let opts = Options {
        password: "p".into(),
        ..Options::default()
    };
    let err = Client::handshake(t, &opts, &Ctx::new(), soon()).unwrap_err();
    assert!(err.contains("WRONGPASS"), "{err}");
    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0][3], "default");
}

/// A reply past the limits, or not RESP, breaks the connection.
#[test]
fn limits() {
    let x40 = "x".repeat(40);
    let replies = vec![
        ("bulk", format!("$100\r\n{}\r\n", "x".repeat(100))),
        ("elems", "*3\r\n:1\r\n:2\r\n:3\r\n".to_owned()),
        ("deep", "*1\r\n*1\r\n*1\r\n:1\r\n".to_owned()),
        ("bytes", format!("*2\r\n$40\r\n{x40}\r\n$40\r\n{x40}\r\n")),
        ("crlf", "$2\r\nabcd\r\n".to_owned()),
        ("len", "$-2\r\n".to_owned()),
        ("type", "?1\r\n".to_owned()),
    ];
    for (name, raw) in replies {
        let (t, _) = scripted(move |a| {
            if a[0] == "HELLO" {
                "%0\r\n".to_owned()
            } else {
                raw.clone()
            }
        });
        let o = Options {
            limits: Limits {
                max_bulk: 50,
                max_elems: 2,
                max_depth: 2,
                max_bytes: 60,
            },
            ..Options::default()
        };
        let mut c = client(t, &o);
        let ctx = Ctx::new();
        assert!(
            c.run(&ctx, soon(), &args(&["ECHO", name])).is_err(),
            "{name}"
        );
        assert!(c.broken().is_some(), "{name}");
        assert!(
            c.run(&ctx, soon(), &args(&["PING"])).is_err(),
            "{name}: answered broken"
        );
    }
}

/// A command's wait ends when its context does, breaking the connection.
#[test]
fn stopped() {
    let (t, _) = scripted(|a| {
        if a[0] == "HELLO" {
            "%0\r\n".to_owned()
        } else {
            String::new()
        }
    });
    let mut c = client(t, &Options::default());
    // A reply that does not come by the deadline breaks the connection.
    assert_eq!(
        c.run(&Ctx::new(), soon(), &args(&["XREAD", "BLOCK", "0"])),
        Err(NetError::Timeout)
    );
    assert!(c.broken().is_some());
    // A context done before a command sends nothing.
    let (t, sent) = scripted(|_| "%0\r\n".to_owned());
    let mut c = client(t, &Options::default());
    let ctx = Ctx::new();
    ctx.cancel();
    assert_eq!(
        c.run(&ctx, soon(), &args(&["XREAD", "BLOCK", "0"])),
        Err(NetError::Stopped)
    );
    assert_eq!(sent.lock().unwrap().len(), 1);
}

/// Bad replies, doubles and values' accessors (fit's `errors_test.go`).
#[test]
fn bad_replies_and_values() {
    let l = Limits::default();
    for bad in [
        &b"+OK\n"[..],
        b"\r\n",
        b":x\r\n",
        b"#x\r\n",
        b",x\r\n",
        b"=3\r\nabc\r\n",
    ] {
        assert!(
            resp::parse(bad, &l).is_err(),
            "{}",
            String::from_utf8_lossy(bad)
        );
    }
    assert_eq!(resp::parse(b"$3\r\nab", &l), Ok(None));
    assert_eq!(resp::parse(b"*2\r\n:1\r\n", &l), Ok(None));
    assert!(
        matches!(resp::parse(b",nan\r\n", &l), Ok(Some((Reply::Double(_, f), _))) if f.is_nan())
    );
    assert!(
        matches!(resp::parse(b",inf\r\n", &l), Ok(Some((Reply::Double(_, f), _))) if f == f64::INFINITY)
    );
    assert_eq!(Reply::Int(3).text_str().as_deref(), Some("3"));
    assert_eq!(Reply::Array(vec![Reply::Null]).pairs(), None);
    assert!(Reply::Map(vec![]).pairs().is_some());
    assert_eq!(Reply::Push(vec![]).kind(), "push");
}

#[test]
fn parse_ids() {
    for (id, ok) in [
        ("0-0", true),
        ("1700000000000-12", true),
        ("1", false),
        ("a-1", false),
        ("1-", false),
        ("-1-1", false),
    ] {
        assert_eq!(parse_id(id).is_some(), ok, "{id}");
    }
}

// ---- The connectors ------------------------------------------------------------------------

fn conf(module_json: &str, sink: bool) -> Result<akit_config::Config, String> {
    let (src, snk) = if sink {
        (
            r#"{"module": "generate"}"#.to_owned(),
            module_json.to_owned(),
        )
    } else {
        (module_json.to_owned(), r#"{"module": "memory"}"#.to_owned())
    };
    akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {src}, "sinks": [{{"name": "s", "sink": {snk}}}]}}]}}}}"#
        ),
        None,
    )
    .map_err(|e| e.to_string())
}

fn sink_of(srv: &Server, params: &str) -> RedisSink {
    let c = conf(
        &format!(r#"{{"module": "redis", "params": {params}}}"#),
        true,
    )
    .unwrap();
    let SinkModule::Redis(s) = &c.sync.unwrap().pipelines[0].sinks[0].sink else {
        panic!()
    };
    crate::sink(s.clone(), srv.dialer()).unwrap()
}

fn source_of(srv: &Server, params: &str) -> RedisSource {
    let c = conf(
        &format!(r#"{{"module": "redis", "params": {params}}}"#),
        false,
    )
    .unwrap();
    let SourceConf::Redis(s) = &c.sync.unwrap().pipelines[0].source else {
        panic!()
    };
    crate::source(s.clone(), srv.dialer()).unwrap()
}

fn config_error(params: &str, sink: bool) -> String {
    match conf(
        &format!(r#"{{"module": "redis", "params": {params}}}"#),
        sink,
    ) {
        Ok(_) => String::new(),
        Err(e) => e,
    }
}

/// fit's `TestProvision`: what the config refuses (the files and the environment are the
/// module's, below).
#[test]
fn provision() {
    for (sink, params, want) in [
        (true, "{}", ""),
        (
            true,
            r#"{"mode": "keys", "value": "hash", "ttl": "1m", "username": "u", "password_env": "AKIT_TEST_REDIS_PW"}"#,
            "",
        ),
        (
            true,
            r#"{"tls": true, "ca_file": "c", "cert_file": "c", "key_file": "k", "server_name": "r"}"#,
            "",
        ),
        (true, r#"{"address": "nohost"}"#, "not a host and port"),
        (true, r#"{"protocol": 1}"#, "not 2 or 3"),
        (true, r#"{"username": "u"}"#, "username needs password_env"),
        (
            true,
            r#"{"password_env": "1-x"}"#,
            "not an environment variable's name",
        ),
        (true, r#"{"ca_file": "x.pem"}"#, "ca_file needs tls"),
        (
            true,
            r#"{"tls": true, "cert_file": "c.pem"}"#,
            "go together",
        ),
        (true, r#"{"mode": "keys", "stream": "s"}"#, "mode stream's"),
        (true, r#"{"mode": "keys", "max_len": 5}"#, "mode stream's"),
        (
            true,
            r#"{"mode": "keys", "key": "{table}"}"#,
            "only {namespace} and {key}",
        ),
        (
            true,
            r#"{"mode": "keys", "ttl": "1us"}"#,
            "less than a millisecond",
        ),
        (true, r#"{"mode": "keys", "ttl": "-1s"}"#, "negative"),
        (true, r#"{"value": "hash"}"#, "mode keys'"),
        (true, r#"{"ttl": "1m"}"#, "mode keys'"),
        (true, r#"{"stream": "a{namespace"}"#, "without a }"),
        (true, r#"{"stream": "a}"}"#, "without a {"),
        (
            true,
            r#"{"form": "record", "op_field": "op"}"#,
            "holds the operation",
        ),
        (true, r#"{"mode": "other"}"#, "is not one of"),
        (false, r#"{"streams": ["a", "b"]}"#, ""),
        (false, r#"{"streams": ["a", "a"]}"#, "named twice"),
        (false, r#"{"streams": []}"#, "no streams"),
        (false, r#"{}"#, "streams"),
        (false, r#"{"streams": ["a"], "count": 100001}"#, "maximum"),
    ] {
        let got = config_error(params, sink);
        if want.is_empty() {
            assert!(got.is_empty(), "{params}: {got}");
        } else {
            assert!(got.contains(want), "{params}: {got:?}, want {want:?}");
        }
    }
    // The password's variable, read when the module loads.
    let srv = Server::default();
    let c = conf(
        r#"{"module": "redis", "params": {"password_env": "AKIT_TEST_REDIS_UNSET_VAR"}}"#,
        true,
    )
    .unwrap();
    let SinkModule::Redis(s) = &c.sync.unwrap().pipelines[0].sinks[0].sink else {
        panic!()
    };
    let err = crate::sink(s.clone(), srv.dialer()).unwrap_err();
    assert!(err.contains("not set"), "{err}");
}

fn map(fs: Vec<(&str, Value)>) -> Value {
    Value::Map(fs.into_iter().map(|(n, v)| Field::new(n, v)).collect())
}

fn rec(ns: &str, op: Op, id: i64, fields: Vec<(&str, Value)>) -> Arc<Record> {
    let mut r = Record::default();
    r.namespace = ns.to_owned();
    r.op = Some(op);
    r.key = map(vec![("id", Value::Int(id))]);
    if op == Op::Delete {
        r.before = map(fields);
    } else {
        r.after = map(fields);
    }
    Arc::new(r)
}

fn plain(ns: &str, op: Option<Op>, key: Value, after: Value) -> Arc<Record> {
    let mut r = Record::default();
    r.namespace = ns.to_owned();
    r.op = op;
    r.key = key;
    r.after = after;
    Arc::new(r)
}

/// The commands each mode sends (fit's `TestSinkCommands`).
#[test]
fn sink_commands() {
    let srv = Server::default();
    let v = || ("v", Value::String("x".into()));
    let n = || ("n", Value::Null);
    let m = || ("m", map(vec![("a", Value::Int(1))]));
    let a = || ("a", Value::Array(vec![Value::Int(1), Value::Bool(true)]));
    let key_only = plain(
        "t",
        Some(Op::Delete),
        map(vec![("id", Value::Int(3))]),
        Value::Null,
    );
    let null_row = rec("t", Op::Insert, 4, vec![n()]);
    let batch = [
        rec("t", Op::Insert, 1, vec![v(), n(), m(), a()]),
        rec("t", Op::Delete, 2, vec![v()]),
        plain("t", Some(Op::Ddl), Value::Null, Value::Null),
        key_only,
    ];
    let with_null = [batch[0].clone(), batch[1].clone(), null_row];
    for (params, b, want) in [
        (
            r#"{"op_field": "op", "max_len": 100}"#,
            &batch[..],
            vec![
                r#"XADD t MAXLEN ~ 100 * op insert v x m {"a":1} a [1,true]"#,
                "XADD t MAXLEN ~ 100 * op delete v x",
                "XADD t MAXLEN ~ 100 * op delete id 3",
            ],
        ),
        (
            r#"{"stream": "s:{namespace}:{key}", "max_pipeline": 1}"#,
            &batch[..2],
            vec![
                r#"XADD s:t:1 * v x m {"a":1} a [1,true]"#,
                "XADD s:t:2 * v x",
            ],
        ),
        (
            r#"{"mode": "keys", "ttl": "2s"}"#,
            &batch[..],
            vec![
                r#"SET t:1 {"v":"x","n":null,"m":{"a":1},"a":[1,true]} PX 2000"#,
                "DEL t:2",
                "DEL t:3",
            ],
        ),
        (
            r#"{"mode": "keys"}"#,
            &batch[..1],
            vec![r#"SET t:1 {"v":"x","n":null,"m":{"a":1},"a":[1,true]}"#],
        ),
        (
            r#"{"mode": "keys", "value": "hash", "ttl": "2s", "key": "k:{key}"}"#,
            &with_null[..],
            vec![
                "MULTI",
                "DEL k:1",
                r#"HSET k:1 v x m {"a":1} a [1,true]"#,
                "PEXPIRE k:1 2000",
                "EXEC",
                "DEL k:2",
                "MULTI",
                "DEL k:4",
                "EXEC",
            ],
        ),
    ] {
        srv.reset();
        sink_of(&srv, params).write(&Ctx::new(), b).unwrap();
        assert_eq!(srv.sent(), want, "{params}");
    }
    // form record: one field holding the record, read back whole.
    srv.reset();
    sink_of(&srv, r#"{"form": "record"}"#)
        .write(&Ctx::new(), &batch[..1])
        .unwrap();
    let doc = srv.sent()[0]
        .strip_prefix("XADD t * record ")
        .unwrap()
        .to_owned();
    assert_eq!(Record::from_json(&doc).unwrap().after, batch[0].after);
    srv.reset();
    sink_of(&srv, r#"{"mode": "keys", "value": "record"}"#)
        .write(&Ctx::new(), &batch[..1])
        .unwrap();
    assert!(srv.sent()[0].starts_with("SET t:1 {"));
}

/// Records that cannot be written fail for good, those before them written (fit's
/// `TestSinkRecordErrors`).
#[test]
fn sink_record_errors() {
    let good = rec("t", Op::Insert, 1, vec![("v", Value::Int(1))]);
    let nan = rec(
        "t",
        Op::Insert,
        1,
        vec![("m", map(vec![("f", Value::Float(f64::NAN))]))],
    );
    let ins = Some(Op::Insert);
    let cases: Vec<(&str, Arc<Record>, &str)> = vec![
        (
            r#"{"mode": "keys"}"#,
            plain("x", ins, Value::Null, map(vec![])),
            "no key",
        ),
        (
            r#"{"mode": "keys"}"#,
            plain("x", ins, map(vec![]), Value::Null),
            "no fields",
        ),
        (
            r#"{"mode": "keys"}"#,
            plain("x", ins, map(vec![("id", Value::Null)]), Value::Null),
            "is null",
        ),
        (
            r#"{"mode": "keys", "key": "{key}"}"#,
            plain("", ins, Value::String(String::new()), Value::Null),
            "empty",
        ),
        (
            r#"{"mode": "keys", "value": "hash"}"#,
            plain("x", ins, Value::Int(1), Value::Int(2)),
            "not a map",
        ),
        (
            r#"{"mode": "keys", "value": "hash"}"#,
            nan.clone(),
            "the field m",
        ),
        (r#"{"mode": "keys"}"#, nan.clone(), "JSON number"),
        (r#"{"mode": "keys", "value": "record"}"#, nan.clone(), ""),
        (r#"{"form": "record"}"#, nan.clone(), ""),
        (
            "{}",
            rec("t", Op::Insert, 1, vec![("n", Value::Null)]),
            "no field that is not null",
        ),
        (
            r#"{"timeout": "5s"}"#,
            plain("x", ins, Value::Null, Value::Int(2)),
            "not a map",
        ),
        (
            "{}",
            plain("", ins, Value::Null, map(vec![("a", Value::Int(1))])),
            "empty",
        ),
        (
            r#"{"entry_id": "key"}"#,
            rec("t", Op::Insert, 1, vec![("v", Value::Int(1))]),
            "not an entry ID",
        ),
        (
            r#"{"entry_id": "key"}"#,
            plain("t", ins, map(vec![("k", Value::Int(1))]), Value::Null),
            "no id field",
        ),
        (
            r#"{"stream": "{key}"}"#,
            plain("t", ins, Value::Null, map(vec![("a", Value::Int(1))])),
            "no key",
        ),
        (
            "{}",
            plain("t", None, Value::Null, map(vec![("a", Value::Int(1))])),
            "",
        ),
    ];
    for (params, bad, want) in cases {
        let g = if params.contains("entry_id") {
            plain("t", ins, Value::String("1-1".into()), good.after.clone())
        } else {
            good.clone()
        };
        let res = sink_of(&Server::default(), params).write(&Ctx::new(), &[g, bad.clone()]);
        if want.is_empty() {
            continue; // written, or refused as the JSON allows: only no panic
        }
        let e = res.unwrap_err();
        assert!(
            e.index == Some(1) && e.permanent && e.error.contains(want),
            "{params} {bad:?}: {e:?}, want {want:?}"
        );
    }
}

fn inject(srv: &Server, f: impl Fn(&[String]) -> Option<String> + Send + 'static) {
    srv.set_inject(Some(Box::new(f)));
}

/// What a write's errors say: the record the server refused, for good or not, those before it
/// written; an entry at or below its stream's last, with IDs from the keys, written (fit's
/// `TestSinkServerErrors`).
#[test]
fn sink_server_errors() {
    let srv = Server::default();
    inject(&srv, |a| {
        (a.len() > 1 && a[1] == "oom")
            .then(|| "-OOM command not allowed when used memory > 'maxmemory'.\r\n".to_owned())
    });
    srv.state()
        .strs
        .insert("wrong".into(), b"a string".to_vec());
    let s = sink_of(&srv, r#"{"max_pipeline": 2}"#);
    let one = || vec![("v", Value::Int(1))];
    let mut batch = vec![
        rec("a", Op::Insert, 1, one()),
        rec("b", Op::Insert, 2, one()),
        rec("c", Op::Insert, 3, one()),
        rec("wrong", Op::Insert, 4, one()),
    ];
    let ctx = Ctx::new();
    let e = s.write(&ctx, &batch).unwrap_err();
    assert!(
        e.index == Some(3) && e.permanent && e.error.contains("WRONGTYPE"),
        "{e:?}"
    );
    batch[3] = rec("oom", Op::Insert, 4, one());
    let e = s.write(&ctx, &batch).unwrap_err();
    assert!(e.index == Some(3) && !e.permanent, "OOM: {e:?}");
    let e = s.write(&ctx, &batch[3..]).unwrap_err();
    assert!(e.index.is_none() && !e.permanent, "OOM first: {e:?}");
    let e = s
        .write(&ctx, &[batch[0].clone(), batch[3].clone()])
        .unwrap_err();
    assert!(e.index == Some(1) && !e.permanent, "OOM second: {e:?}");
    // A hash's MULTI: an error inside EXEC.
    let hs = sink_of(
        &srv,
        r#"{"mode": "keys", "value": "hash", "key": "{namespace}"}"#,
    );
    let e = hs
        .write(&ctx, &[batch[0].clone(), batch[3].clone()])
        .unwrap_err();
    assert!(e.index == Some(1) && !e.permanent, "OOM in EXEC: {e:?}");
    srv.set_inject(None);
    // Entry IDs from the keys: a replay's entries are written already; 0-0 refused for good.
    let ids = sink_of(&srv, r#"{"stream": "dup", "entry_id": "key"}"#);
    let r = plain(
        "x",
        Some(Op::Message),
        map(vec![("id", Value::String("5-1".into()))]),
        map(one()),
    );
    for _ in 0..2 {
        ids.write(&ctx, std::slice::from_ref(&r)).unwrap();
    }
    let zero = plain(
        "x",
        Some(Op::Message),
        Value::String("0-0".into()),
        map(one()),
    );
    let e = sink_of(&srv, r#"{"stream": "zero", "entry_id": "key"}"#)
        .write(&ctx, &[zero])
        .unwrap_err();
    assert!(e.permanent, "0-0: {e:?}");
    // The server gone: an error that may pass.
    srv.state().refuse = Some("connection refused".into());
    srv.cut();
    let e = s.write(&ctx, &batch[..1]).unwrap_err();
    assert!(!e.permanent, "no server: {e:?}");
}

/// A hash's `MULTI` refused queueing, or `EXEC` aborted (fit's `TestSinkMultiErrors`).
#[test]
fn sink_multi_errors() {
    let srv = Server::default();
    let hs = sink_of(
        &srv,
        r#"{"mode": "keys", "value": "hash", "key": "{namespace}"}"#,
    );
    let one = || vec![("v", Value::Int(1))];
    let both = [
        rec("a", Op::Insert, 1, one()),
        rec("b", Op::Insert, 2, one()),
    ];
    inject(&srv, |a| {
        (a[0] == "HSET" && a[1] == "b").then(|| {
            "-WRONGTYPE Operation against a key holding the wrong kind of value\r\n".to_owned()
        })
    });
    let e = hs.write(&Ctx::new(), &both).unwrap_err();
    assert!(e.index == Some(1) && e.error.contains("WRONGTYPE"), "{e:?}");
    inject(&srv, |a| {
        (a[0] == "EXEC")
            .then(|| "-EXECABORT Transaction discarded because of previous errors.\r\n".to_owned())
    });
    // The fake answers EXEC itself, as fit's does: only no panic.
    let _ = hs.write(&Ctx::new(), &both);
}

/// Which server errors may pass (fit's `TestTransient`).
#[test]
fn transient_errors() {
    let srv = Server::default();
    inject(&srv, |a| {
        (a[0] == "XADD").then(|| format!("-{} x\r\n", a[1]))
    });
    let s = sink_of(&srv, "{}");
    for (code, transient) in [
        ("LOADING", true),
        ("READONLY", true),
        ("NOPERM", true),
        ("ERR", false),
        ("WRONGTYPE", false),
    ] {
        let e = s
            .write(
                &Ctx::new(),
                &[rec(code, Op::Insert, 1, vec![("a", Value::Int(1))])],
            )
            .unwrap_err();
        assert_eq!(e.permanent, !transient, "{code}: {e:?}");
    }
}

fn run_once(src: &RedisSource, from: Option<&str>) -> Result<Vec<Record>, String> {
    let got = Mutex::new(Vec::new());
    let emit = |r: Record| {
        got.lock().unwrap().push(r);
        Ok(())
    };
    let run = Run::new(from.map(str::to_owned), true, "p", &emit);
    src.run(&Ctx::new(), &run)?;
    Ok(got.into_inner().unwrap())
}

fn ms(t: Option<Time>) -> i64 {
    t.map_or(-1, |t| t.secs * 1000 + i64::from(t.nanos / 1_000_000))
}

/// Streams read in RESP3 and RESP2, from a checkpoint for one stream and after the last entry
/// for the other, a job ending when nothing more comes (fit's `TestSourceReads`).
#[test]
fn source_reads() {
    for protocol in [3, 2] {
        let srv = Server::default();
        srv.add("a", 999, 0, &["n", "0"]);
        srv.state()
            .streams
            .get_mut("a")
            .unwrap()
            .push(crate::fake::Entry {
                ms: 1000,
                seq: 0,
                fields: vec![
                    b"n".to_vec(),
                    b"1".to_vec(),
                    b"b".to_vec(),
                    vec![0xff, 0xfe],
                ],
            });
        srv.add("a", 1000, 1, &["record", "bad"]);
        let doc = |r: Record| r.to_json().unwrap();
        let mut del = Record::default();
        del.op = Some(Op::Delete);
        del.key = Value::Int(7);
        del.namespace = "orig".into();
        del.tx.id = "x".into();
        del.tx.first = true;
        let mut ins = Record::default();
        ins.op = Some(Op::Insert);
        ins.key = Value::Int(8);
        ins.after = map(vec![]);
        let mut timed = Record::default();
        timed.op = Some(Op::Insert);
        timed.key = Value::Int(9);
        timed.commit_time = Some(Time::utc(1_767_312_000, 0));
        srv.add("b", 900, 0, &["n", "0"]);
        srv.add("b", 2000, 0, &["record", &doc(del)]);
        srv.add("b", 2001, 0, &["record", &doc(ins)]);
        srv.add("b", 2002, 0, &["x", "y", "record", &doc(timed)]);
        let src = source_of(
            &srv,
            &format!(
                r#"{{"streams": ["a", "b"], "form": "record", "snapshot": "never", "count": 7, "protocol": {protocol}}}"#
            ),
        );
        // b's last entry, 2002-0, is where never starts: rewind it to 900-0.
        inject(&srv, |a| {
            (a[0] == "XREVRANGE")
                .then(|| "*1\r\n*2\r\n$5\r\n900-0\r\n*2\r\n$1\r\nn\r\n$1\r\n0\r\n".to_owned())
        });
        let got = run_once(&src, Some(r#"{"streams":{"a":"999-0"}}"#)).unwrap();
        assert_eq!(
            srv.sent(),
            vec![
                "XREVRANGE b + - COUNT 1",
                "XREAD COUNT 7 STREAMS a b 999-0 900-0",
                "XREAD COUNT 7 STREAMS a b 1000-1 2002-0",
            ]
        );
        assert_eq!(got.len(), 5);
        let r0 = &got[0];
        assert_eq!(r0.op, Some(Op::Message));
        assert_eq!(r0.namespace, "a");
        assert_eq!(r0.after.get("n"), Some(&Value::String("1".into())));
        assert!(matches!(r0.after.get("b"), Some(Value::Bytes(_))));
        assert_eq!(r0.key.get("id"), Some(&Value::String("1000-0".into())));
        assert_eq!(ms(r0.commit_time), 1000);
        assert_eq!(
            r0.position.as_deref(),
            Some(r#"{"streams":{"a":"1000-0","b":"900-0"}}"#)
        );
        assert_eq!(got[1].op, Some(Op::Message));
        assert_eq!(
            got[1].after.get("record"),
            Some(&Value::String("bad".into()))
        );
        let r2 = &got[2];
        assert_eq!(r2.op, Some(Op::Delete));
        assert_eq!(r2.namespace, "orig");
        assert_eq!(r2.key, Value::Int(7));
        assert_eq!(r2.source, "redis");
        assert!(r2.tx.id.is_empty());
        assert_eq!(ms(r2.commit_time), 2000);
        assert_eq!(
            r2.position.as_deref(),
            Some(r#"{"streams":{"a":"1000-1","b":"2000-0"}}"#)
        );
        assert_eq!(got[3].namespace, "b");
        assert_eq!(got[4].commit_time.map(|t| t.secs), Some(1_767_312_000));
        // A namespace of the source's own names every record.
        srv.set_inject(None);
        let src = source_of(
            &srv,
            &format!(
                r#"{{"streams": ["b"], "form": "record", "namespace": "ns", "protocol": {protocol}}}"#
            ),
        );
        for r in run_once(&src, None).unwrap() {
            assert_eq!(r.namespace, "ns");
        }
    }
}

/// Entries read as they are added, with `BLOCK`, until the pipeline stops; a stream added
/// after the checkpoint starts at its first entry; `emit`'s error ends the run (fit's
/// `TestSourceWaits`).
#[test]
fn source_waits() {
    let srv = Server::default();
    let src = Arc::new(source_of(
        &srv,
        r#"{"streams": ["s", "t"], "block": "10ms"}"#,
    ));
    srv.add("t", 1, 0, &["a", "1"]);
    let ctx = Ctx::new();
    let (tx, rx) = std::sync::mpsc::channel::<Record>();
    let tx = Mutex::new(tx);
    let (s2, c2) = (Arc::clone(&src), ctx.clone());
    let h = std::thread::spawn(move || {
        let emit = |r: Record| {
            let _ = tx.lock().unwrap().send(r);
            Ok(())
        };
        let run = Run::new(
            Some(r#"{"streams":{"s":"0-0","gone":"1-1"}}"#.into()),
            false,
            "p",
            &emit,
        );
        s2.run(&c2, &run)
    });
    let r = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(r.namespace, "t");
    std::thread::sleep(Duration::from_millis(30)); // a few XREADs find nothing
    srv.add("s", 5, 0, &["a", "2"]);
    let r = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(r.namespace, "s");
    assert_eq!(
        r.position.as_deref(),
        Some(r#"{"streams":{"s":"5-0","t":"1-0"}}"#)
    );
    ctx.cancel();
    let res = h.join().unwrap();
    assert!(res.is_err());
    let emit = |_: Record| Err(akit_sync::Stopped);
    let run = Run::new(None, false, "p", &emit);
    assert!(src.run(&Ctx::new(), &run).is_err());
}

/// A bad checkpoint, a server that refuses, replies `XREAD` would not give, and a server gone
/// fail the run (fit's `TestSourceErrors`).
#[test]
fn source_errors() {
    let srv = Server::default();
    srv.add("s", 1, 0, &["a", "1"]);
    let src = source_of(&srv, r#"{"streams": ["s"], "snapshot": "never"}"#);
    for (from, want) in [
        ("{", "the checkpoint"),
        (r#"{"streams":{"s":"x"}}"#, "the checkpoint's ID"),
    ] {
        let e = run_once(&src, Some(from)).unwrap_err();
        assert!(e.contains(want), "{from}: {e}");
    }
    let b = |s: &str| format!("${}\r\n{s}\r\n", s.len());
    let arr = |e: &[String]| format!("*{}\r\n{}", e.len(), e.concat());
    for (reply, want) in [
        ("-NOPERM no\r\n".to_owned(), "NOPERM"),
        (":1\r\n".to_owned(), "answered a integer"),
        (arr(&[arr(&[b("other"), arr(&[])])]), "not asked for"),
        (arr(&[arr(&[b("s"), b("x")])]), "answered a array"),
        (arr(&[arr(&[b("s")])]), "answered a array"),
        (format!("%1\r\n{}:1\r\n", b("s")), "answered a map"),
        (
            arr(&[arr(&[b("s"), arr(&[arr(&[b("1-0")])])])]),
            "an entry that is",
        ),
        (
            arr(&[arr(&[b("s"), arr(&[arr(&[b("x"), arr(&[])])])])]),
            "an entry ID",
        ),
        (
            arr(&[arr(&[b("s"), arr(&[arr(&[b("1-0"), arr(&[b("odd")])])])])]),
            "fields that are",
        ),
    ] {
        let r = reply.clone();
        inject(&srv, move |a| (a[0] == "XREAD").then(|| r.clone()));
        let e = run_once(&src, Some(r#"{"streams":{"s":"0-0"}}"#)).unwrap_err();
        assert!(e.contains(want), "{reply:?}: {e}, want {want:?}");
    }
    // A reply of no entries ends a job.
    let none = arr(&[arr(&[b("s"), arr(&[])])]);
    inject(&srv, move |a| (a[0] == "XREAD").then(|| none.clone()));
    run_once(&src, Some(r#"{"streams":{"s":"0-0"}}"#)).unwrap();
    // A null entry's fields are none.
    let null = arr(&[arr(&[
        b("s"),
        arr(&[arr(&[b("1-0"), "*-1\r\n".to_owned()])]),
    ])]);
    inject(&srv, move |a| {
        (a[0] == "XREAD" && a[a.len() - 1] == "0-0").then(|| null.clone())
    });
    run_once(&src, Some(r#"{"streams":{"s":"0-0"}}"#)).unwrap();
    inject(&srv, |a| {
        (a[0] == "XREVRANGE").then(|| "-ERR no\r\n".to_owned())
    });
    let e = run_once(&src, None).unwrap_err();
    assert!(e.contains("the last entry"), "{e}");
    srv.set_inject(None);
    srv.state().refuse = Some("connection refused".into());
    srv.cut();
    assert!(run_once(&src, Some(r#"{"streams":{"s":"0-0"}}"#)).is_err());
    assert!(run_once(&src, None).is_err());
}

/// A test's connection of its own, `PING`ed, refused or not (fit's `TestConnTest`).
#[test]
fn conn_test() {
    let srv = Server::default();
    let ctx = Ctx::new();
    let s = sink_of(&srv, r#"{"db": 2}"#);
    let src = source_of(&srv, r#"{"streams": ["s"], "protocol": 2}"#);
    s.test(&ctx).unwrap();
    src.test(&ctx).unwrap();
    assert!(srv.sent().contains(&"PING".to_owned()));
    inject(&srv, |a| {
        (a[0] == "PING").then(|| {
            "-NOPERM this user has no permissions to run the 'ping' command\r\n".to_owned()
        })
    });
    let e = s.test(&ctx).unwrap_err();
    assert!(e.contains("PING: redis: NOPERM"), "{e}");
    inject(&srv, |a| (a[0] == "PING").then(|| "?\r\n".to_owned()));
    assert!(src.test(&ctx).is_err());
    srv.state().refuse = Some("connection refused".into());
    assert!(src.test(&ctx).is_err());
}

/// A connection the server cut is dialled again for the next write.
#[test]
fn redial_after_a_cut() {
    let srv = Server::default();
    let s = sink_of(&srv, "{}");
    let r = rec("t", Op::Insert, 1, vec![("v", Value::Int(1))]);
    s.write(&Ctx::new(), std::slice::from_ref(&r)).unwrap();
    srv.cut();
    let e: WriteError = s.write(&Ctx::new(), std::slice::from_ref(&r)).unwrap_err();
    assert!(!e.permanent);
    s.write(&Ctx::new(), &[r]).unwrap();
    assert_eq!(srv.state().dials, 2);
}

#[allow(dead_code)]
fn _dialer_is_object_safe(_: &dyn Dialer) {}

/// A stream copied into another through a pipeline killed at its crash points in turn and
/// started again from its checkpoint, with entry IDs from the source's: the copy holds every
/// entry once (fit's `TestCopyAcrossKills`, in RESP2 as before Redis 6).
#[test]
fn copy_across_kills() {
    use akit_sync::{Options as RtOptions, Point, Runtime};
    use std::sync::atomic::{AtomicU32, Ordering};
    const TOTAL: u64 = 600;
    let srv = Server::default();
    srv.state().no_hello = true;
    for i in 0..TOTAL {
        let n = i.to_string();
        srv.add("src", 1000 + i / 3, i % 3, &["n", &n]);
    }
    let dir = std::env::temp_dir().join(format!(
        "akit-sync-redis-kills-{}-{}",
        std::process::id(),
        Time::now().nanos
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let cfg = akit_config::from_json(
        &format!(
            r#"{{"sync": {{"state_dir": {dir:?}, "pipelines": [{{"name": "p", "checkpoint_interval": "1ms",
                "queue": {{"max_records": 30}},
                "source": {{"module": "redis", "params": {{"streams": ["src"], "count": 17, "block": "5ms"}}}},
                "sinks": [{{"name": "r", "batch": {{"max_records": 9, "max_wait": "1ms"}},
                    "sink": {{"module": "redis", "params": {{"stream": "dst", "entry_id": "key", "max_pipeline": 4}}}}}}]}}]}}}}"#,
            dir = dir.display().to_string()
        ),
        None,
    )
    .unwrap()
    .sync
    .unwrap();
    let s2 = srv.clone();
    let new: crate::NewDialer = Arc::new(move |_, _| Ok(s2.dialer()));
    let options = |crash| RtOptions {
        registry: crate::register_with(akit_sync::Registry::standard(), &new),
        crash,
        log: Some(Arc::new(|_, _| {})),
        ..RtOptions::default()
    };
    let copied = || srv.state().streams.get("dst").map_or(0, Vec::len) as u64;
    for round in 0..12usize {
        if copied() >= TOTAL {
            break;
        }
        let at = Point::ALL[round % Point::ALL.len()];
        let nth = u32::try_from(1 + round * 7).unwrap();
        let seen = Arc::new(AtomicU32::new(0));
        let rt = Runtime::new(options(Some(Arc::new(move |_: &str, p: Point| {
            p == at && seen.fetch_add(1, Ordering::SeqCst) + 1 == nth
        }))));
        rt.apply(Some(&cfg)).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        rt.close(Duration::from_secs(10));
    }
    let rt = Runtime::new(options(None));
    rt.apply(Some(&cfg)).unwrap();
    let until = Instant::now() + Duration::from_secs(60);
    while copied() < TOTAL && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(2));
    }
    rt.close(Duration::from_secs(10));
    let st = srv.state();
    let ids = |k: &str| -> Vec<(String, Vec<Vec<u8>>)> {
        st.streams
            .get(k)
            .map(|v| v.iter().map(|e| (e.id(), e.fields.clone())).collect())
            .unwrap_or_default()
    };
    let (src, dst) = (ids("src"), ids("dst"));
    drop(st);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(dst.len(), src.len(), "the copy's entries");
    assert!(src == dst, "the copy differs");
}

/// The real network: the sink writes and the source reads back over TCP through akio, on an
/// engine of the module's own, against the fake served on a loopback port.
#[test]
fn over_tcp() {
    let srv = Server::default();
    let addr = srv.serve_tcp();
    let reg = crate::register(akit_sync::Registry::standard());
    let snk_conf = conf(
        &format!(r#"{{"module": "redis", "params": {{"address": "{addr}", "stream": "s"}}}}"#),
        true,
    )
    .unwrap();
    let SinkModule::Redis(sc) = &snk_conf.sync.unwrap().pipelines[0].sinks[0].sink else {
        panic!()
    };
    let d = crate::net::dialer(&sc.conn, &reg).unwrap();
    let s = crate::sink(sc.clone(), d).unwrap();
    let recs: Vec<Arc<Record>> = (0..300)
        .map(|i| {
            rec(
                "t",
                Op::Insert,
                i,
                vec![("v", Value::String("x".repeat(1000)))],
            )
        })
        .collect();
    s.write(&Ctx::new(), &recs).unwrap();
    s.test(&Ctx::new()).unwrap();
    let src_conf = conf(
        &format!(r#"{{"module": "redis", "params": {{"address": "{addr}", "streams": ["s"], "count": 50}}}}"#),
        false,
    )
    .unwrap();
    let SourceConf::Redis(rc) = &src_conf.sync.unwrap().pipelines[0].source else {
        panic!()
    };
    let src = crate::source(rc.clone(), crate::net::dialer(&rc.conn, &reg).unwrap()).unwrap();
    let got = run_once(&src, None).unwrap();
    assert_eq!(got.len(), 300);
    assert_eq!(
        got[299].after.get("v"),
        Some(&Value::String("x".repeat(1000)))
    );
    // A server that refuses: an error, not a hang.
    let dead = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let c = conf(
        &format!(r#"{{"module": "redis", "params": {{"address": "{dead}", "timeout": "2s"}}}}"#),
        true,
    )
    .unwrap();
    let SinkModule::Redis(dc) = &c.sync.unwrap().pipelines[0].sinks[0].sink else {
        panic!()
    };
    let ds = crate::sink(dc.clone(), crate::net::dialer(&dc.conn, &reg).unwrap()).unwrap();
    let e = ds.write(&Ctx::new(), &recs[..1]).unwrap_err();
    assert!(!e.permanent, "{e:?}");
}
