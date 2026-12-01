//! The matrix's sources (fit's `mxSources` and `mxSources2`). Each makes its table (or
//! collection, topic, queue, stream) of the run's name holding the model's rows, and says how to
//! apply the load and read the rows back.
//!
//! The sources of changes: PostgreSQL, MySQL, MongoDB, TiDB through TiCDC, Debezium's events in
//! Kafka (the first round, fit's I192), and Debezium's events in RabbitMQ, NATS JetStream,
//! Pulsar and MQTT, SQL Server through CDC and Doris polled by a cursor (the second round, fit's
//! I222).

use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::model::{Kind, Model, Op, Row, State, lines};
use super::servers::{
    Doris, Mongo, Mqtt, Mssql, My, Nats, Pg, Pulsar, Rabbit, ctx, env, js, kafka_brokers,
    kafka_client, kafka_topic, mongo_docs, mongo_run, my_exec, pg_exec, pg_lines,
};
use super::sinks::{MY_TABLE, my_rows};

/// Applies a transaction of the load; called from one thread, in order.
pub(crate) type Apply = Box<dyn FnMut(&[Op]) -> Result<(), String> + Send>;

/// Makes a source ready for a run of a name, holding the model's rows.
pub(crate) type Setup = Box<dyn Fn(&str, &Model) -> SourceRun + Send + Sync>;

/// A source made ready for one run (fit's `mxRun`): its pipeline's source and transforms, the
/// load's applier, the source's rows as it holds them (none for a source that holds none: a
/// topic, a queue or a stream, whose rows are the model's), and what drops what it made.
pub(crate) struct SourceRun {
    pub(crate) source: String,
    pub(crate) transforms: String,
    pub(crate) apply: Apply,
    pub(crate) state: Option<Box<dyn FnMut() -> State + Send>>,
    pub(crate) cleanup: Box<dyn FnOnce() + Send>,
}

/// A source of the matrix (fit's `mxSource`): `family` is what `AKIT_SYNC_MATRIX_SOURCES`
/// names; `txs`, whether the load writes transactions of several changes; `rekey`, whether it
/// changes keys.
pub(crate) struct Source {
    pub(crate) name: String,
    pub(crate) family: &'static str,
    pub(crate) txs: bool,
    pub(crate) rekey: bool,
    pub(crate) setup: Setup,
}

/// The families of the matrix's sources.
pub(crate) const FAMILIES: &[&str] = &[
    "postgres", "mysql", "mongo", "tidb", "kafka", "rabbitmq", "nats", "pulsar", "mqtt", "mssql",
    "doris",
];

/// Whether `AKIT_SYNC_MATRIX_SOURCES` (families separated by commas or spaces) picks the family;
/// every one when unset.
pub(crate) fn pick(family: &str) -> bool {
    env("AKIT_SYNC_MATRIX_SOURCES").is_none_or(|l| l.split([',', ' ']).any(|f| f.trim() == family))
}

/// The sources of the environment, and why each family picked has none.
pub(crate) fn sources() -> (Vec<Source>, Vec<String>) {
    let mut out = Vec::new();
    let mut none = Vec::new();
    for family in FAMILIES {
        if !pick(family) {
            continue;
        }
        // Each broker of MQTT's is a source (fit's `mqttBrokers`): Mosquitto and EMQX.
        if *family == "mqtt" {
            let bs = Mqtt::from_env();
            if bs.is_empty() {
                none.push(format!("{family}: no server in the environment"));
            }
            for b in bs {
                out.push(Source {
                    name: b.name.clone(),
                    family,
                    txs: false,
                    rekey: true,
                    setup: Box::new(move |run, m| mqtt(&b, run, m)),
                });
            }
            continue;
        }
        let s = match *family {
            "postgres" => Pg::from_env().map(|s| Source {
                name: format!("postgres{}", s.version),
                family,
                txs: true,
                rekey: true,
                setup: Box::new(move |run, m| postgres(&s, run, m)),
            }),
            "mysql" => My::from_env().map(|s| Source {
                name: s.name.clone(),
                family,
                txs: true,
                rekey: true,
                setup: Box::new(move |run, m| mysql(&s, run, m)),
            }),
            "mongo" => Mongo::from_env().map(|s| Source {
                name: "mongo".into(),
                family,
                txs: false,
                rekey: false,
                setup: Box::new(move |run, m| mongo(&s, run, m)),
            }),
            "tidb" => Tidb::from_env().map(|s| Source {
                name: "tidb".into(),
                family,
                txs: true,
                rekey: true,
                setup: Box::new(move |run, m| tidb(&s, run, m)),
            }),
            "kafka" => kafka_brokers().map(|b| Source {
                name: "kafka".into(),
                family,
                txs: false,
                rekey: true,
                setup: Box::new(move |run, m| kafka(&b, run, m)),
            }),
            "rabbitmq" => Rabbit::from_env().map(|s| Source {
                name: format!("rabbitmq{}", safe(&s.name)),
                family,
                txs: false,
                rekey: true,
                setup: Box::new(move |run, m| rabbitmq(&s, run, m)),
            }),
            "nats" => Nats::from_env().map(|s| Source {
                name: s.name.clone(),
                family,
                txs: false,
                rekey: true,
                setup: Box::new(move |run, m| nats(&s, run, m)),
            }),
            "pulsar" => Pulsar::from_env().map(|s| Source {
                name: s.name.clone(),
                family,
                txs: false,
                rekey: true,
                setup: Box::new(move |run, m| pulsar(&s, run, m)),
            }),
            "mssql" => Mssql::from_env().map(|s| Source {
                name: format!("mssql{}", s.name),
                family,
                txs: true,
                rekey: true,
                setup: Box::new(move |run, m| mssql(&s, run, m)),
            }),
            "doris" => Doris::from_env().map(|s| Source {
                name: "doris".into(),
                family,
                txs: false,
                rekey: true,
                setup: Box::new(move |run, m| doris(&s, run, m)),
            }),
            _ => None,
        };
        match s {
            Some(s) => out.push(s),
            None => none.push(format!("{family}: no server in the environment")),
        }
    }
    (out, none)
}

/// A server's name made a run's, which names tables: letters and digits (fit's `mxSafe`).
fn safe(name: &str) -> String {
    name.chars().filter(char::is_ascii_alphanumeric).collect()
}

/// A string quoted as SQL: SQL Server's `N'...'`, or MySQL's with its backslashes.
fn quote(s: &str, mssql: bool) -> String {
    if mssql {
        format!("N'{}'", s.replace('\'', "''"))
    } else {
        format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
    }
}

fn sql_n(n: Option<i64>) -> String {
    n.map_or_else(|| "NULL".to_owned(), |n| n.to_string())
}

// PostgreSQL.

pub(crate) fn pg_source(pg: &Pg, run: &str) -> String {
    format!(
        r#"{{"module": "postgres", "params": {{{}, "publication": {run:?}, "slot": {run:?}, "create": true,
            "tables": [{}], "status_interval": "100ms", "chunk_rows": 50}}}}"#,
        pg.params(),
        js(&format!("{run}.t"))
    )
}

pub(crate) fn postgres(pg: &Pg, run: &str, m: &Model) -> SourceRun {
    use akit_sync::Value;
    let mut c = pg.connect();
    pg_exec(&mut c, &format!("DROP SCHEMA IF EXISTS {run} CASCADE"));
    pg_exec(&mut c, &format!("CREATE SCHEMA {run}"));
    pg_exec(
        &mut c,
        &format!(
            "CREATE TABLE {run}.t (id bigint PRIMARY KEY, v text NOT NULL, n bigint, ver bigint NOT NULL)"
        ),
    );
    let vals = |id: i64, r: &Row| {
        vec![
            Value::Int(id),
            Value::String(r.v.clone()),
            r.n.map_or(Value::Null, Value::Int),
            Value::Int(r.ver),
        ]
    };
    for (id, r) in &m.rows {
        c.exec(
            &format!("INSERT INTO {run}.t VALUES ($1, $2, $3, $4)"),
            &vals(*id, r),
        )
        .unwrap_or_else(|e| panic!("insert: {e}"));
    }
    let mut lc = pg.connect();
    pg_exec(&mut lc, &format!("SET search_path = {run}"));
    let pg2 = pg.clone();
    let r2 = run.to_owned();
    let r3 = run.to_owned();
    SourceRun {
        source: pg_source(pg, run),
        transforms: "[]".into(),
        apply: Box::new(move |ops| {
            let multi = ops.len() > 1;
            if multi {
                lc.simple_query("BEGIN").map_err(|e| e.to_string())?;
            }
            for op in ops {
                let res = match op.kind {
                    Kind::Insert => lc.exec(
                        "INSERT INTO t (id, v, n, ver) VALUES ($1, $2, $3, $4)",
                        &vals(op.id, &op.row),
                    ),
                    Kind::Update => {
                        let v = vals(op.id, &op.row);
                        lc.exec(
                            "UPDATE t SET v = $1, n = $2, ver = $3 WHERE id = $4",
                            &[v[1].clone(), v[2].clone(), v[3].clone(), Value::Int(op.id)],
                        )
                    }
                    Kind::Delete => lc.exec("DELETE FROM t WHERE id = $1", &[Value::Int(op.id)]),
                    Kind::Rekey => lc.exec(
                        "UPDATE t SET id = $1, ver = $2 WHERE id = $3",
                        &[Value::Int(op.to), Value::Int(op.row.ver), Value::Int(op.id)],
                    ),
                };
                res.map_err(|e| format!("{:?} {}: {e}", op.kind, op.id))?;
            }
            if multi {
                lc.simple_query("COMMIT").map_err(|e| e.to_string())?;
            }
            Ok(())
        }),
        state: Some(Box::new(move || {
            lines(pg_lines(
                &mut c,
                &format!(
                    "SELECT id || '|' || v || '|' || coalesce(n::text, '~') || '|' || ver FROM {r2}.t"
                ),
            ))
        })),
        cleanup: Box::new(move || {
            let mut c = pg2.connect();
            // The source's walsender may take a moment to go.
            for _ in 0..100 {
                if c.simple_query(&format!(
                    "SELECT pg_drop_replication_slot(slot_name) FROM pg_replication_slots WHERE slot_name = '{r3}'"
                ))
                .is_ok()
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let _ = c.simple_query(&format!("DROP PUBLICATION IF EXISTS {r3}"));
            let _ = c.simple_query(&format!("DROP SCHEMA IF EXISTS {r3} CASCADE"));
        }),
    }
}

// MySQL.

fn server_id() -> u32 {
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    1000 + n % 1_000_000
}

pub(crate) fn my_source(my: &My, db: &str) -> String {
    format!(
        r#"{{"module": "mysql", "params": {{{}, "server_id": {}, "heartbeat": "1s", "tables": [{}]}}}}"#,
        my.params(),
        server_id(),
        js(&format!("{db}.t"))
    )
}

/// Makes the database `db` with the table `t` holding the model's rows, in MySQL's protocol.
fn my_table(c: &mut akit_sync_mysql::wire::Conn, db: &str, m: &Model) {
    use akit_sync_mysql::wire::Param;
    for q in [
        format!("DROP DATABASE IF EXISTS {db}"),
        format!("CREATE DATABASE {db}"),
        format!("USE {db}"),
        MY_TABLE.to_owned(),
    ] {
        my_exec(c, &q, &[]).unwrap_or_else(|e| panic!("{e}"));
    }
    for (id, r) in &m.rows {
        let n = r.n.map_or(Param::Null, Param::Int);
        my_exec(
            c,
            "INSERT INTO t VALUES (?, ?, ?, ?)",
            &[Param::Int(*id), Param::Str(&r.v), n, Param::Int(r.ver)],
        )
        .unwrap_or_else(|e| panic!("{e}"));
    }
}

/// Applies a transaction in MySQL's protocol, between BEGIN and COMMIT when it has more than one
/// change (fit's `mxSQL`).
fn my_apply(c: &mut akit_sync_mysql::wire::Conn, ops: &[Op]) -> Result<(), String> {
    use akit_sync_mysql::wire::Param;
    let multi = ops.len() > 1;
    if multi {
        my_exec(c, "BEGIN", &[])?;
    }
    for op in ops {
        let n = op.row.n.map_or(Param::Null, Param::Int);
        let res = match op.kind {
            Kind::Insert => my_exec(
                c,
                "INSERT INTO t (id, v, n, ver) VALUES (?, ?, ?, ?)",
                &[
                    Param::Int(op.id),
                    Param::Str(&op.row.v),
                    n,
                    Param::Int(op.row.ver),
                ],
            ),
            Kind::Update => my_exec(
                c,
                "UPDATE t SET v = ?, n = ?, ver = ? WHERE id = ?",
                &[
                    Param::Str(&op.row.v),
                    n,
                    Param::Int(op.row.ver),
                    Param::Int(op.id),
                ],
            ),
            Kind::Delete => my_exec(c, "DELETE FROM t WHERE id = ?", &[Param::Int(op.id)]),
            Kind::Rekey => my_exec(
                c,
                "UPDATE t SET id = ?, ver = ? WHERE id = ?",
                &[Param::Int(op.to), Param::Int(op.row.ver), Param::Int(op.id)],
            ),
        };
        res.map_err(|e| format!("{:?} {}: {e}", op.kind, op.id))?;
    }
    if multi {
        my_exec(c, "COMMIT", &[])?;
    }
    Ok(())
}

fn mysql(my: &My, run: &str, m: &Model) -> SourceRun {
    let db = run.to_lowercase();
    let mut c = my.root();
    my_table(&mut c, &db, m);
    let mut lc = my.root();
    my_exec(&mut lc, &format!("USE {db}"), &[]).unwrap_or_else(|e| panic!("{e}"));
    let my2 = my.clone();
    let (d2, d3) = (db.clone(), db.clone());
    SourceRun {
        source: my_source(my, &db),
        transforms: "[]".into(),
        apply: Box::new(move |ops| my_apply(&mut lc, ops)),
        state: Some(Box::new(move || my_rows(&mut c, &format!("{d2}.t")))),
        cleanup: Box::new(move || {
            let mut c = my2.root();
            let _ = my_exec(&mut c, &format!("DROP DATABASE IF EXISTS {d3}"), &[]);
        }),
    }
}

// MongoDB.

/// The database of the MongoDB source's collections.
const MONGO_DB: &str = "akit_mx";

pub(crate) fn mongo_source(mg: &Mongo, run: &str) -> String {
    format!(
        r#"{{"module": "mongo", "params": {{{}, "database": {}, "collections": [{}], "max_await": "50ms"}}}}"#,
        mg.params(),
        js(MONGO_DB),
        js(run)
    )
}

/// `_id` renamed `id`, as the other sources' rows have it.
const MONGO_TRANSFORMS: &str = r#"[{"module": "fields", "params": {"rename": {"_id": "id"}}}]"#;

fn mongo_doc(id: i64, r: &Row) -> akit_sync_mongo::wire::D {
    use akit_sync_mongo::doc;
    doc! {"_id" => id, "v" => r.v.as_str(), "n" => r.n.map_or(akit_sync::Value::Null, akit_sync::Value::Int), "ver" => r.ver}
}

/// MongoDB has no transactions here and no key changes (`_id` is immutable): a key change is a
/// delete and an insert (fit's `mxMongoSource`).
fn mongo(mg: &Mongo, run: &str, m: &Model) -> SourceRun {
    use akit_sync_mongo::doc;
    let c = mg.client();
    let _ = mongo_run(&c, MONGO_DB, &doc! {"drop" => run}); // fails when there is none
    let docs: Vec<_> = m.rows.iter().map(|(id, r)| mongo_doc(*id, r)).collect();
    for chunk in docs.chunks(500) {
        mongo_run(
            &c,
            MONGO_DB,
            &doc! {"insert" => run, "documents" => chunk.to_vec(), "writeConcern" => doc!{"w" => "majority"}},
        )
        .unwrap_or_else(|e| panic!("{e}"));
    }
    let lc = mg.client();
    let (r1, r2, r3) = (run.to_owned(), run.to_owned(), run.to_owned());
    let mg2 = mg.clone();
    SourceRun {
        source: mongo_source(mg, run),
        transforms: MONGO_TRANSFORMS.into(),
        apply: Box::new(move |ops| {
            for op in ops {
                let del = || doc! {"delete" => r1.as_str(), "deletes" => vec![doc!{"q" => doc!{"_id" => op.id}, "limit" => 1i32}]};
                let ins = |id| doc! {"insert" => r1.as_str(), "documents" => vec![mongo_doc(id, &op.row)]};
                let cmds = match op.kind {
                    Kind::Insert => vec![ins(op.id)],
                    Kind::Update => {
                        let set = doc! {"v" => op.row.v.as_str(), "n" => op.row.n.map_or(akit_sync::Value::Null, akit_sync::Value::Int), "ver" => op.row.ver};
                        vec![
                            doc! {"update" => r1.as_str(), "updates" => vec![doc!{"q" => doc!{"_id" => op.id}, "u" => doc!{"$set" => set}}]},
                        ]
                    }
                    Kind::Delete => vec![del()],
                    Kind::Rekey => vec![del(), ins(op.to)],
                };
                for cmd in &cmds {
                    mongo_run(&lc, MONGO_DB, cmd)?;
                }
            }
            Ok(())
        }),
        state: Some(Box::new(move || {
            let mut s = State::new();
            for d in mongo_docs(&c, MONGO_DB, &r2) {
                let (id, l) = super::model::json_line(&d);
                s.insert(id, l);
            }
            s
        })),
        cleanup: Box::new(move || {
            let c = mg2.client();
            let _ = mongo_run(&c, MONGO_DB, &doc! {"drop" => r3.as_str()});
        }),
    }
}

// TiDB.

/// TiDB and TiCDC of `tests/sync/tidb.sh`, with the Kafka of `kafka.sh`.
#[derive(Clone)]
pub(crate) struct Tidb {
    pub(crate) addr: String,
    pub(crate) container: String,
    pub(crate) cdc_kafka: String,
    pub(crate) brokers: Vec<String>,
}

impl Tidb {
    pub(crate) fn from_env() -> Option<Tidb> {
        Some(Tidb {
            addr: env("AKIT_SYNC_TICDC_TIDB")?,
            container: env("AKIT_SYNC_TICDC_CONTAINER")?,
            cdc_kafka: env("AKIT_SYNC_TICDC_KAFKA")?,
            brokers: kafka_brokers()?,
        })
    }

    fn conn(&self, db: &str) -> akit_sync_mysql::wire::Conn {
        super::servers::my_dial(akit_sync_mysql::wire::Config {
            address: self.addr.clone(),
            user: "root".into(),
            database: db.to_owned(),
            timeout: super::servers::TIMEOUT,
            ..akit_sync_mysql::wire::Config::default()
        })
    }

    fn cdc(&self, args: &[&str]) -> Result<(), String> {
        let out = Command::new("docker")
            .args(["exec", &self.container, "/cdc", "cli", "changefeed"])
            .args(args)
            .arg("--server=http://127.0.0.1:8300")
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(format!(
                "cdc {args:?}: {}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ))
        }
    }
}

pub(crate) fn tidb_source(t: &Tidb, db: &str, topic: &str) -> String {
    format!(
        r#"{{"module": "tidb", "params": {{"address": {}, "tables": [{}], "page_rows": 70,
            "kafka": {{"brokers": [{}], "topics": [{}], "max_wait": "100ms"}}}}}}"#,
        js(&t.addr),
        js(&format!("{db}.t")),
        t.brokers
            .iter()
            .map(|b| js(b))
            .collect::<Vec<_>>()
            .join(", "),
        js(topic)
    )
}

/// A TiDB table read through a TiCDC changefeed into Kafka, in canal-json, after a snapshot
/// (fit's `mxTiDBSource`).
fn tidb(t: &Tidb, run: &str, m: &Model) -> SourceRun {
    let db = run.to_lowercase();
    let mut c = t.conn("");
    // TiDB answers before TiKV's regions do (9005, Region is unavailable) once just started.
    let mut i = 0;
    while let Err(e) = my_exec(&mut c, &format!("CREATE DATABASE IF NOT EXISTS {db}"), &[]) {
        i += 1;
        assert!(i < 180, "{e}");
        std::thread::sleep(Duration::from_secs(1));
    }
    my_table(&mut c, &db, m);
    let kc = kafka_client(&t.brokers);
    let topic = format!("akit-mx-{db}");
    kafka_topic(&kc, &topic, 3, 3);
    let id = topic.replace('_', "-");
    let first = t.cdc_kafka.split(',').next().unwrap_or_default();
    let uri = format!(
        "kafka://{first}/{topic}?protocol=canal-json&enable-tidb-extension=true&partition-num=3&replication-factor=3&max-message-bytes=1048576"
    );
    t.cdc(&[
        "create",
        &format!("--changefeed-id={id}"),
        &format!("--sink-uri={uri}"),
    ])
    .unwrap_or_else(|e| panic!("{e}"));
    let mut lc = t.conn(&db);
    let t2 = t.clone();
    let d2 = db.clone();
    SourceRun {
        source: tidb_source(t, &db, &topic),
        transforms: "[]".into(),
        apply: Box::new(move |ops| my_apply(&mut lc, ops)),
        state: Some(Box::new(move || my_rows(&mut c, &format!("{d2}.t")))),
        cleanup: Box::new(move || {
            let _ = t2.cdc(&["remove", &format!("--changefeed-id={id}")]);
            let mut c = t2.conn("");
            let _ = my_exec(&mut c, &format!("DROP DATABASE IF EXISTS {db}"), &[]);
            let _ = kafka_client(&t2.brokers).delete_topics(
                &ctx(),
                Duration::from_secs(30),
                &[topic.as_str()],
            );
        }),
    }
}

// Debezium's events, in Kafka and the queues.

/// The Debezium change event of a change of `id` (op `c`, `u`, `r` or `d`), its row after (none
/// for a delete), committed at `ver` milliseconds past an epoch (fit's `mxEvent`).
fn event(run: &str, op: &str, id: i64, r: Option<&Row>, ver: i64) -> String {
    let (before, after) = match r {
        None => (format!(r#"{{"id":{id}}}"#), "null".to_owned()),
        Some(r) => (
            "null".to_owned(),
            format!(
                r#"{{"id":{id},"v":{},"n":{},"ver":{}}}"#,
                js(&r.v),
                r.n.map_or_else(|| "null".to_owned(), |n| n.to_string()),
                r.ver
            ),
        ),
    };
    let ts = 1_700_000_000_000i64 + ver;
    format!(
        r#"{{"op":{},"before":{before},"after":{after},"ts_ms":{ts},"source":{{"db":"mx","table":{},"ts_ms":{ts}}}}}"#,
        js(op),
        js(run)
    )
}

/// The events of a transaction of the load, with each one's key: a key change is a delete and a
/// create (fit's `mxEvents`).
fn events(run: &str, ops: &[Op]) -> Vec<(i64, String)> {
    let mut out = Vec::new();
    for op in ops {
        match op.kind {
            Kind::Insert => out.push((op.id, event(run, "c", op.id, Some(&op.row), op.row.ver))),
            Kind::Update => out.push((op.id, event(run, "u", op.id, Some(&op.row), op.row.ver))),
            Kind::Delete => out.push((op.id, event(run, "d", op.id, None, op.row.ver))),
            Kind::Rekey => {
                out.push((op.id, event(run, "d", op.id, None, op.row.ver)));
                out.push((op.to, event(run, "c", op.to, Some(&op.row), op.row.ver)));
            }
        }
    }
    out
}

/// The model's rows as read events.
fn snapshot_events(run: &str, m: &Model) -> Vec<(i64, String)> {
    m.rows
        .iter()
        .map(|(id, r)| (*id, event(run, "r", *id, Some(r), r.ver)))
        .collect()
}

/// A queue's records' keys built from their id: Debezium's events carry the key in Kafka's
/// message key, which these brokers have none of (fit's `mxKeyByID`).
const KEY_BY_ID: &str = r#"[{"module": "key", "params": {"fields": ["id"]}}]"#;

pub(crate) fn kafka_source(brokers: &[String], topic: &str) -> String {
    format!(
        r#"{{"module": "kafka", "params": {{"brokers": [{}], "topics": [{}], "codec": {{"module": "debezium"}},
            "tombstones": "skip", "max_wait": "100ms"}}}}"#,
        brokers.iter().map(|b| js(b)).collect::<Vec<_>>().join(", "),
        js(topic)
    )
}

/// Debezium's change events (without the schema envelope) in a topic of three partitions, each
/// key's in one, as a Debezium connector writes them: a delete followed by its tombstone. The
/// source's rows are the model's (fit's `mxKafkaSource`).
fn kafka(brokers: &[String], run: &str, m: &Model) -> SourceRun {
    use akit_sync_kafka::wire::{KRecord, ProduceBatch, ProduceOptions, partition_for};
    let c = kafka_client(brokers);
    let topic = format!("akit-mx-{run}");
    kafka_topic(
        &c,
        &topic,
        3,
        i16::try_from(brokers.len().min(3)).unwrap_or(1),
    );
    let t2 = topic.clone();
    let produce = move |c: &akit_sync_kafka::wire::Client, recs: Vec<(i64, Option<String>)>| {
        let mut parts: Vec<(i32, Vec<KRecord>)> = Vec::new();
        for (id, v) in recs {
            let key = format!(r#"{{"id":{id}}}"#).into_bytes();
            let p = partition_for(&key, 3);
            let r = KRecord {
                key: Some(key),
                value: v.map(String::into_bytes),
                ..KRecord::default()
            };
            match parts.iter_mut().find(|(q, _)| *q == p) {
                Some((_, rs)) => rs.push(r),
                None => parts.push((p, vec![r])),
            }
        }
        let batches: Vec<ProduceBatch> = parts
            .into_iter()
            .map(|(partition, records)| ProduceBatch {
                topic: t2.clone(),
                partition,
                records,
            })
            .collect();
        let res = c
            .produce(&ctx(), ProduceOptions::default(), &batches)
            .map_err(|e| e.to_string())?;
        match res.into_iter().find_map(|r| r.err) {
            Some(e) => Err(e.to_string()),
            None => Ok(()),
        }
    };
    let initial = snapshot_events(run, m)
        .into_iter()
        .map(|(id, e)| (id, Some(e)))
        .collect();
    produce(&c, initial).unwrap_or_else(|e| panic!("produce: {e}"));
    let run2 = run.to_owned();
    let (b2, t3) = (brokers.to_vec(), topic.clone());
    SourceRun {
        source: kafka_source(brokers, &topic),
        transforms: "[]".into(),
        apply: Box::new(move |ops| {
            let mut recs = Vec::new();
            for (id, e) in events(&run2, ops) {
                let delete = e.starts_with(r#"{"op":"d""#);
                recs.push((id, Some(e)));
                if delete {
                    recs.push((id, None)); // the tombstone
                }
            }
            produce(&c, recs)
        }),
        state: None,
        cleanup: Box::new(move || {
            let _ =
                kafka_client(&b2).delete_topics(&ctx(), Duration::from_secs(30), &[t3.as_str()]);
        }),
    }
}

pub(crate) fn rabbit_source(r: &Rabbit, queue: &str) -> String {
    format!(
        r#"{{"module": "rabbitmq", "params": {{"addresses": [{}], "username": {}, "password_env": "AKIT_SYNC_RABBITMQ_PASSWORD",
            "queues": [{}], "prefetch": 300, "codec": {{"module": "debezium"}}}}}}"#,
        js(&r.addr),
        js(&r.user),
        js(queue)
    )
}

/// A quorum queue of the events, consumed with a prefetch, each delivery acknowledged once every
/// sink has it (fit's `mxRabbitSource`).
fn rabbitmq(r: &Rabbit, run: &str, m: &Model) -> SourceRun {
    use akit_sync_rabbitmq::wire::{FieldValue, Properties, Table};
    let mut c = r.conn();
    let queue = format!("akit-mx-{run}");
    let mut args = Table::new();
    args.insert("x-queue-type".into(), FieldValue::Str("quorum".into()));
    c.queue_declare(&ctx(), &queue, false, true, &args)
        .unwrap_or_else(|e| panic!("the queue {queue}: {e}"));
    let q2 = queue.clone();
    let send = move |c: &mut akit_sync_rabbitmq::wire::Conn, bodies: Vec<(i64, String)>| {
        let ctx = ctx();
        let props = Properties {
            delivery_mode: 2,
            ..Properties::default()
        };
        let mut seqs = Vec::new();
        for (_, b) in &bodies {
            seqs.push(
                c.publish(&ctx, "", &q2, false, &props, b.as_bytes())
                    .map_err(|e| e.to_string())?,
            );
        }
        if let (Some(first), Some(last)) = (seqs.first(), seqs.last()) {
            let nacked = c
                .wait_confirms(&ctx, *first, *last)
                .map_err(|e| e.to_string())?;
            if !nacked.is_empty() {
                return Err(format!("nacked: {nacked:?}"));
            }
        }
        Ok(())
    };
    send(&mut c, snapshot_events(run, m)).unwrap_or_else(|e| panic!("publish: {e}"));
    let run2 = run.to_owned();
    let r2 = r.clone();
    SourceRun {
        source: rabbit_source(r, &queue),
        transforms: KEY_BY_ID.into(),
        apply: Box::new(move |ops| send(&mut c, events(&run2, ops))),
        state: None,
        // The wire client deletes no queue: the run's queue goes with the server, which
        // tests/sync/matrix.sh removes at its end.
        cleanup: Box::new(move || drop((r2, queue))),
    }
}

pub(crate) fn nats_source(n: &Nats, stream: &str) -> String {
    format!(
        r#"{{"module": "nats", "params": {{"servers": [{}], "username": {}, "password_env": "AKIT_SYNC_NATS_PASSWORD",
            "stream": {}, "consumer": "akit", "create_consumer": true, "ack_wait": "30s", "max_wait": "100ms",
            "codec": {{"module": "debezium"}}}}}}"#,
        n.servers
            .iter()
            .map(|s| js(s))
            .collect::<Vec<_>>()
            .join(", "),
        js(&n.user),
        js(stream)
    )
}

/// A stream of three replicas, read through a durable pull consumer the source makes (fit's
/// `mxNATSSource`).
fn nats(n: &Nats, run: &str, m: &Model) -> SourceRun {
    use akit_sync_nats::wire::{API_PREFIX, Header, StreamConfig};
    let mut c = n.client();
    let stream = format!("MX_{}", run.to_uppercase());
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        let r = c.create_stream(
            &ctx(),
            &StreamConfig {
                name: stream.clone(),
                subjects: vec![format!("{stream}.>")],
                storage: "file".into(),
                replicas: u32::try_from(n.servers.len().min(3)).unwrap_or(1),
                duplicates: 300_000_000_000,
            },
        );
        match r {
            Ok(_) => break,
            Err(e) if std::time::Instant::now() > deadline => panic!("the stream {stream}: {e}"),
            Err(_) => std::thread::sleep(Duration::from_secs(1)),
        }
    }
    let subject = format!("{stream}.e");
    let send = move |c: &mut akit_sync_nats::wire::Client, bodies: Vec<(i64, String)>| {
        let ctx = ctx();
        let mut last: Option<String> = None;
        for (_, b) in &bodies {
            if let Some(t) = last.take() {
                c.cancel_js(&t);
            }
            last = Some(
                c.publish_js(&ctx, &subject, &Header::default(), b.as_bytes())
                    .map_err(|e| e.to_string())?,
            );
        }
        if let Some(t) = last {
            c.wait_js(&ctx, &t, &subject, Duration::from_secs(60))
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    };
    send(&mut c, snapshot_events(run, m)).unwrap_or_else(|e| panic!("publish: {e}"));
    let run2 = run.to_owned();
    let (n2, s2) = (n.clone(), stream.clone());
    SourceRun {
        source: nats_source(n, &stream),
        transforms: KEY_BY_ID.into(),
        apply: Box::new(move |ops| send(&mut c, events(&run2, ops))),
        state: None,
        cleanup: Box::new(move || {
            let mut c = n2.client();
            let _ = c.request(
                &ctx(),
                &format!("{API_PREFIX}STREAM.DELETE.{s2}"),
                None,
                &[],
                Duration::from_secs(10),
            );
        }),
    }
}

pub(crate) fn pulsar_source(p: &Pulsar, topic: &str) -> String {
    format!(
        r#"{{"module": "pulsar", "params": {{"url": {}, "topics": [{}], "codec": {{"module": "debezium"}}}}}}"#,
        js(&p.url),
        js(topic)
    )
}

/// A topic of one partition (none: not partitioned), read from the message IDs in the
/// checkpoint (fit's `mxPulsarSource`).
fn pulsar(p: &Pulsar, run: &str, m: &Model) -> SourceRun {
    use akit_sync_pulsar::wire::{Compression, ProducerMessage};
    let name = format!("akit-mx-{run}");
    let path = format!("/admin/v2/persistent/public/default/{name}");
    let st = p.admin("PUT", &path, "");
    assert!((200..300).contains(&st), "PUT {path}: {st}");
    let topic = format!("persistent://public/default/{name}");
    let c = p.client();
    let mut prod = c
        .create_producer(&ctx(), &topic, "", Compression::Lz4)
        .unwrap_or_else(|e| panic!("a producer of {topic}: {e}"));
    let mut send = move |bodies: Vec<(i64, String)>| -> Result<(), String> {
        // The client is kept as long as its producer.
        let _ = &c;
        let ctx = ctx();
        for chunk in bodies.chunks(100) {
            let msgs: Vec<ProducerMessage> = chunk
                .iter()
                .map(|(_, b)| ProducerMessage {
                    payload: b.as_bytes().to_vec(),
                    ..ProducerMessage::default()
                })
                .collect();
            let seq = prod.send(&msgs).map_err(|e| e.to_string())?;
            prod.receipt(&ctx, seq).map_err(|e| e.to_string())?;
        }
        Ok(())
    };
    send(snapshot_events(run, m)).unwrap_or_else(|e| panic!("publish: {e}"));
    let run2 = run.to_owned();
    let p2 = p.clone();
    SourceRun {
        source: pulsar_source(p, &topic),
        transforms: KEY_BY_ID.into(),
        apply: Box::new(move |ops| send(events(&run2, ops))),
        state: None,
        cleanup: Box::new(move || {
            let _ = p2.admin("DELETE", &format!("{path}?force=true"), "");
        }),
    }
}

pub(crate) fn mqtt_source(b: &Mqtt, client_id: &str, topic: &str) -> String {
    format!(
        r#"{{"module": "mqtt", "params": {{"servers": [{}], "client_id": {}, "topics": [{}], "qos": 1,
            "codec": {{"module": "debezium"}}}}}}"#,
        js(&b.addr),
        js(client_id),
        js(topic)
    )
}

/// A topic of the events at QoS 1, its session made (and subscribed) before the first is
/// published, so that the broker keeps them for the source, which resumes it (fit's
/// `mxMQTTSource`).
fn mqtt(b: &Mqtt, run: &str, m: &Model) -> SourceRun {
    use akit_sync_mqtt::wire::{Message, Subscription};
    let topic = format!("akit-mx/{run}");
    let mut sess = b.dial(run, false, Duration::from_secs(24 * 3600));
    sess.subscribe(
        &ctx(),
        &[Subscription {
            filter: topic.clone(),
            qos: 1,
            ..Subscription::default()
        }],
    )
    .unwrap_or_else(|e| panic!("subscribe {topic}: {e}"));
    sess.close();
    let mut pubc = b.dial(&format!("{run}-pub"), true, Duration::ZERO);
    let t2 = topic.clone();
    let mut send = move |bodies: Vec<(i64, String)>| -> Result<(), String> {
        let ctx = ctx();
        let mut tokens = Vec::new();
        for (_, body) in &bodies {
            let msg = Message {
                topic: t2.clone(),
                qos: 1,
                payload: body.as_bytes().to_vec(),
                ..Message::default()
            };
            if let Some(t) = pubc.send(&ctx, &msg).map_err(|e| e.to_string())? {
                tokens.push(t);
            }
        }
        for t in tokens {
            pubc.wait(&ctx, t).map_err(|e| e.to_string())?;
        }
        Ok(())
    };
    send(snapshot_events(run, m)).unwrap_or_else(|e| panic!("publish: {e}"));
    let run2 = run.to_owned();
    let (b2, id) = (b.clone(), run.to_owned());
    SourceRun {
        source: mqtt_source(b, run, &topic),
        transforms: KEY_BY_ID.into(),
        apply: Box::new(move |ops| send(events(&run2, ops))),
        state: None,
        // The source's session, ended: a clean start of its client ID drops it.
        cleanup: Box::new(move || {
            let mut c = b2.dial(&id, true, Duration::ZERO);
            c.close();
        }),
    }
}

// SQL Server.

pub(crate) fn mssql_source(s: &Mssql, table: &str) -> String {
    format!(
        r#"{{"module": "mssql", "params": {{"address": {}, "username": "sa", "password_env": "AKIT_SYNC_MSSQL_PASSWORD",
            "database": {}, "ca_file": {}, "server_name": "localhost", "poll_interval": "100ms",
            "tables": [{}], "mode": "cdc", "batch_size": 50}}}}"#,
        js(&s.addr),
        js(super::servers::MSSQL_DB),
        js(&s.ca),
        js(&format!("dbo.{table}"))
    )
}

/// A table captured by CDC, read whole then by LSN (fit's `mxMSSQLSource`).
fn mssql(s: &Mssql, run: &str, m: &Model) -> SourceRun {
    use akit_sync_mssql::wire::{Param, Value};
    s.database();
    let mut c = s.dial(super::servers::MSSQL_DB, true);
    Mssql::exec(
        &mut c,
        &format!("CREATE TABLE dbo.{run} (id bigint PRIMARY KEY, v nvarchar(100) NOT NULL, n bigint NULL, ver bigint NOT NULL)"),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    c.exec(
        &ctx(),
        "EXEC sys.sp_cdc_enable_table @source_schema = N'dbo', @source_name = @p1, @role_name = NULL",
        &[Param::value(Value::String(run.to_owned()))],
    )
    .unwrap_or_else(|e| panic!("sp_cdc_enable_table: {e}"));
    let rows: Vec<_> = m.rows.iter().collect();
    for chunk in rows.chunks(500) {
        let vals: Vec<String> = chunk
            .iter()
            .map(|(id, r)| format!("({id}, {}, {}, {})", quote(&r.v, true), sql_n(r.n), r.ver))
            .collect();
        Mssql::exec(
            &mut c,
            &format!("INSERT INTO dbo.{run} VALUES {}", vals.join(",")),
        )
        .unwrap_or_else(|e| panic!("{e}"));
    }
    // The capture job running: the table's first rows in its change table, the job started
    // again every few seconds until they are (it may not run yet, as SQL Server Agent starts
    // after the server).
    let deadline = std::time::Instant::now() + Duration::from_secs(120);
    let mut tries = 0u32;
    loop {
        let q = format!("SELECT TOP 1 1 FROM cdc.dbo_{run}_CT");
        if c.query_all(&ctx(), &q, &[])
            .is_ok_and(|(_, rows)| !rows.is_empty())
        {
            break;
        }
        if std::time::Instant::now() > deadline {
            panic!("{}: CDC's capture job captured nothing in 120s", s.name);
        }
        if tries % 10 == 9 {
            let _ = Mssql::exec(&mut c, "EXEC sys.sp_cdc_start_job @job_type = N'capture'");
        }
        tries += 1;
        std::thread::sleep(Duration::from_millis(500));
    }
    let mut lc = s.dial(super::servers::MSSQL_DB, false);
    let (r1, r2, r3) = (run.to_owned(), run.to_owned(), run.to_owned());
    let s2 = s.clone();
    SourceRun {
        source: mssql_source(s, run),
        transforms: "[]".into(),
        apply: Box::new(move |ops| {
            let stmts: Vec<String> = ops
                .iter()
                .map(|op| match op.kind {
                    Kind::Insert => format!(
                        "INSERT INTO dbo.{r1} VALUES ({}, {}, {}, {})",
                        op.id,
                        quote(&op.row.v, true),
                        sql_n(op.row.n),
                        op.row.ver
                    ),
                    Kind::Update => format!(
                        "UPDATE dbo.{r1} SET v = {}, n = {}, ver = {} WHERE id = {}",
                        quote(&op.row.v, true),
                        sql_n(op.row.n),
                        op.row.ver,
                        op.id
                    ),
                    Kind::Delete => format!("DELETE FROM dbo.{r1} WHERE id = {}", op.id),
                    Kind::Rekey => format!(
                        "UPDATE dbo.{r1} SET id = {}, ver = {} WHERE id = {}",
                        op.to, op.row.ver, op.id
                    ),
                })
                .collect();
            let mut q = stmts.join("; ");
            if stmts.len() > 1 {
                q = format!("BEGIN TRANSACTION; {q}; COMMIT TRANSACTION");
            }
            Mssql::exec(&mut lc, &q)
        }),
        state: Some(Box::new(move || {
            let (_, rows) = c
                .query_all(&ctx(), &format!("SELECT id, v, n, ver FROM dbo.{r2}"), &[])
                .unwrap_or_else(|e| panic!("select: {e}"));
            let mut st = State::new();
            for r in rows {
                let int = |v: Option<&Value>| match v {
                    Some(Value::Int(n)) => Some(*n),
                    _ => None,
                };
                let id = int(r.first()).unwrap_or(-1);
                let v = match r.get(1) {
                    Some(Value::String(s)) => s.clone(),
                    other => format!("{other:?}"),
                };
                st.insert(
                    id,
                    super::model::line(id, &v, int(r.get(2)), int(r.get(3)).unwrap_or(-1)),
                );
            }
            st
        })),
        cleanup: Box::new(move || {
            let mut c = s2.dial(super::servers::MSSQL_DB, true);
            let _ = c.exec(
                &ctx(),
                "EXEC sys.sp_cdc_disable_table @source_schema = N'dbo', @source_name = @p1, @capture_instance = N'all'",
                &[Param::value(Value::String(r3.clone()))],
            );
            let _ = Mssql::exec(&mut c, &format!("DROP TABLE dbo.{r3}"));
        }),
    }
}

// Doris.

/// The database of the Doris source's tables.
const DORIS_DB: &str = "akit_mx";

pub(crate) fn doris_source(d: &Doris, table: &str) -> String {
    format!(
        r#"{{"module": "doris", "params": {{"address": {}, "username": "root", "table": {},
            "key": ["id"], "cursor": "ver", "deleted_column": "deleted", "page_rows": 50, "poll_interval": "100ms"}}}}"#,
        js(&d.addr),
        js(table)
    )
}

/// The deleted flag dropped on the way to the sinks.
const DORIS_TRANSFORMS: &str = r#"[{"module": "fields", "params": {"drop": ["deleted"]}}]"#;

/// A table of the unique model read whole, then polled past the last `ver` read; a delete is the
/// row's deleted flag set, and a key change a delete and an insert (Doris updates no key; fit's
/// `mxDorisSource`).
fn doris(d: &Doris, run: &str, m: &Model) -> SourceRun {
    let table = format!("{DORIS_DB}.{}", run.to_lowercase());
    let mut c = d.conn();
    for q in [
        format!("CREATE DATABASE IF NOT EXISTS {DORIS_DB}"),
        format!("DROP TABLE IF EXISTS {table}"),
        format!(
            "CREATE TABLE {table} (id BIGINT NOT NULL, v VARCHAR(200) NOT NULL, n BIGINT NULL, ver BIGINT NOT NULL, deleted BOOLEAN NOT NULL) \
             UNIQUE KEY(id) DISTRIBUTED BY HASH(id) BUCKETS 2 PROPERTIES (\"replication_num\" = \"1\", \"enable_unique_key_merge_on_write\" = \"true\")"
        ),
    ] {
        my_exec(&mut c, &q, &[]).unwrap_or_else(|e| panic!("{e}"));
    }
    let row = |id: i64, r: &Row| {
        format!(
            "({id}, {}, {}, {}, false)",
            quote(&r.v, false),
            sql_n(r.n),
            r.ver
        )
    };
    let vals: Vec<String> = m.rows.iter().map(|(id, r)| row(*id, r)).collect();
    for chunk in vals.chunks(500) {
        my_exec(
            &mut c,
            &format!("INSERT INTO {table} VALUES {}", chunk.join(",")),
            &[],
        )
        .unwrap_or_else(|e| panic!("{e}"));
    }
    let mut lc = d.conn();
    let (t1, t2, t3) = (table.clone(), table.clone(), table.clone());
    let d2 = d.clone();
    SourceRun {
        source: doris_source(d, &table),
        transforms: DORIS_TRANSFORMS.into(),
        apply: Box::new(move |ops| {
            for op in ops {
                let del = format!(
                    "UPDATE {t1} SET deleted = true, ver = {} WHERE id = {}",
                    op.row.ver, op.id
                );
                let stmts = match op.kind {
                    Kind::Insert => {
                        vec![format!("INSERT INTO {t1} VALUES {}", row(op.id, &op.row))]
                    }
                    Kind::Update => vec![format!(
                        "UPDATE {t1} SET v = {}, n = {}, ver = {} WHERE id = {}",
                        quote(&op.row.v, false),
                        sql_n(op.row.n),
                        op.row.ver,
                        op.id
                    )],
                    Kind::Delete => vec![del],
                    Kind::Rekey => vec![
                        del,
                        format!("INSERT INTO {t1} VALUES {}", row(op.to, &op.row)),
                    ],
                };
                for q in stmts {
                    my_exec(&mut lc, &q, &[])
                        .map_err(|e| format!("{:?} {}: {e}", op.kind, op.id))?;
                }
            }
            Ok(())
        }),
        state: Some(Box::new(move || {
            lines(super::servers::my_lines(
                &mut c,
                &format!(
                    "SELECT CONCAT_WS('|', id, v, IFNULL(n, '~'), ver) FROM {t2} WHERE deleted = false"
                ),
            ))
        })),
        cleanup: Box::new(move || {
            let mut c = d2.conn();
            let _ = my_exec(&mut c, &format!("DROP TABLE IF EXISTS {t3}"), &[]);
        }),
    }
}
