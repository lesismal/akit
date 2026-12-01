//! The sinks every source is run against (fit's `mxSinks`): PostgreSQL, MySQL, MongoDB,
//! Elasticsearch, ClickHouse and Redis (keys), one server each. Each makes its table of the run's
//! name and gives the pipeline's sink and a reader of its rows.

use super::model::{State, json_line, lines};
use super::servers::{
    Ch, Es, Mongo, My, Pg, Redis, Sinks, js, mongo_docs, my_exec, my_lines, pg_exec, pg_lines,
};

/// A sink made ready for a run: the pipeline's sink (its `module` and `params`), a reader of
/// its rows, and what drops its table.
pub(crate) struct SinkRun {
    pub(crate) name: &'static str,
    pub(crate) sink: String,
    pub(crate) read: Box<dyn FnMut() -> State + Send>,
    pub(crate) cleanup: Box<dyn FnOnce() + Send>,
}

/// The sinks of the run `run`, their tables made.
pub(crate) fn setup(s: &Sinks, run: &str) -> Vec<SinkRun> {
    vec![
        postgres(&s.pg, run),
        mysql(&s.my, run),
        mongo(&s.mongo, run),
        elasticsearch(&s.es, run),
        clickhouse(&s.ch, run),
        redis(&s.redis, run),
    ]
}

/// The pipeline's sinks, as configs: offline, for the configs' check.
pub(crate) fn configs(s: &Sinks, run: &str) -> Vec<String> {
    vec![
        pg_sink(&s.pg, &format!("{run}_sink")),
        my_sink(&s.my, &format!("{}_sink", run.to_lowercase())),
        mongo_sink(&s.mongo, run),
        es_sink(&s.es, &run.to_lowercase()),
        ch_sink(&s.ch, run),
        redis_sink(&s.redis, run),
    ]
}

fn pg_sink(pg: &Pg, schema: &str) -> String {
    format!(
        r#"{{"module": "postgres", "params": {{{}, "table": {}, "transactions": "source"}}}}"#,
        pg.params(),
        js(&format!("{schema}.t"))
    )
}

fn postgres(pg: &Pg, run: &str) -> SinkRun {
    let schema = format!("{run}_sink");
    let mut c = pg.connect();
    pg_exec(&mut c, &format!("DROP SCHEMA IF EXISTS {schema} CASCADE"));
    pg_exec(&mut c, &format!("CREATE SCHEMA {schema}"));
    pg_exec(
        &mut c,
        &format!(
            "CREATE TABLE {schema}.t (id bigint PRIMARY KEY, v text NOT NULL, n bigint, ver bigint NOT NULL)"
        ),
    );
    let pg2 = pg.clone();
    let s2 = schema.clone();
    SinkRun {
        name: "postgres",
        sink: pg_sink(pg, &schema),
        read: Box::new(move || {
            lines(pg_lines(
                &mut c,
                &format!(
                    "SELECT id || '|' || v || '|' || coalesce(n::text, '~') || '|' || ver FROM {schema}.t"
                ),
            ))
        }),
        cleanup: Box::new(move || {
            let mut c = pg2.connect();
            let _ = c.simple_query(&format!("DROP SCHEMA IF EXISTS {s2} CASCADE"));
        }),
    }
}

fn my_sink(my: &My, db: &str) -> String {
    format!(
        r#"{{"module": "mysql", "params": {{{}, "database": {}, "table": {}, "transactions": "source"}}}}"#,
        my.params(),
        js(db),
        js(&format!("{db}.t"))
    )
}

/// The table of the matrix in MySQL's protocol.
pub(crate) const MY_TABLE: &str = "CREATE TABLE t (id BIGINT NOT NULL PRIMARY KEY, v VARCHAR(64) NOT NULL, n BIGINT NULL, ver BIGINT NOT NULL)";

/// A table's rows, in MySQL's protocol.
pub(crate) fn my_rows(c: &mut akit_sync_mysql::wire::Conn, table: &str) -> State {
    lines(my_lines(
        c,
        &format!("SELECT CONCAT_WS('|', id, v, IFNULL(n, '~'), ver) FROM {table}"),
    ))
}

fn mysql(my: &My, run: &str) -> SinkRun {
    let db = format!("{}_sink", run.to_lowercase());
    let mut c = my.root();
    for q in [
        format!("DROP DATABASE IF EXISTS {db}"),
        format!("CREATE DATABASE {db}"),
        format!("USE {db}"),
        MY_TABLE.to_owned(),
    ] {
        my_exec(&mut c, &q, &[]).unwrap_or_else(|e| panic!("{e}"));
    }
    let my2 = my.clone();
    let d2 = db.clone();
    SinkRun {
        name: "mysql",
        sink: my_sink(my, &db),
        read: Box::new(move || my_rows(&mut c, &format!("{db}.t"))),
        cleanup: Box::new(move || {
            let mut c = my2.root();
            let _ = my_exec(&mut c, &format!("DROP DATABASE IF EXISTS {d2}"), &[]);
        }),
    }
}

/// The database of the MongoDB sink's collections.
const MONGO_SINK_DB: &str = "akit_mx_sink";

fn mongo_sink(m: &Mongo, run: &str) -> String {
    format!(
        r#"{{"module": "mongo", "params": {{{}, "database": {}, "collection": {}}}}}"#,
        m.params(),
        js(MONGO_SINK_DB),
        js(run)
    )
}

fn mongo(m: &Mongo, run: &str) -> SinkRun {
    use akit_sync_mongo::doc;
    let c = m.client();
    let r2 = run.to_owned();
    let m2 = m.clone();
    let coll = run.to_owned();
    SinkRun {
        name: "mongo",
        sink: mongo_sink(m, run),
        read: Box::new(move || {
            let mut s = State::new();
            for d in mongo_docs(&c, MONGO_SINK_DB, &coll) {
                let (id, l) = json_line(&d);
                s.insert(id, l);
            }
            s
        }),
        cleanup: Box::new(move || {
            let c = m2.client();
            let _ = super::servers::mongo_run(&c, MONGO_SINK_DB, &doc! {"drop" => r2.as_str()});
        }),
    }
}

fn es_sink(es: &Es, index: &str) -> String {
    format!(
        r#"{{"module": "elasticsearch", "params": {{{}, "index": {}}}}}"#,
        es.params(),
        js(index)
    )
}

fn elasticsearch(es: &Es, run: &str) -> SinkRun {
    let index = run.to_lowercase();
    let (status, body) = es.call(
        akio_http::Method::Put,
        &format!("/{index}"),
        r#"{"settings": {"number_of_replicas": 0}}"#,
    );
    assert!(status < 300, "the index {index}: {status} {body}");
    let es2 = es.clone();
    let es3 = es.clone();
    let i2 = index.clone();
    SinkRun {
        name: "elasticsearch",
        sink: es_sink(es, &index),
        read: Box::new(move || {
            let mut s = State::new();
            for (id, doc) in es2.docs(&index) {
                let (n, mut l) = json_line(&doc);
                if n.to_string() != id {
                    l = format!("_id {id}: {l}");
                }
                s.insert(n, l);
            }
            s
        }),
        cleanup: Box::new(move || {
            es3.call(
                akio_http::Method::Delete,
                &format!("/{i2}?ignore_unavailable=true"),
                "",
            );
        }),
    }
}

/// The database of the ClickHouse sink's tables.
const CH_DB: &str = "akit_mx";

fn ch_sink(ch: &Ch, run: &str) -> String {
    format!(
        r#"{{"module": "clickhouse", "params": {{{}, "database": {}, "table": {}}}}}"#,
        ch.params(),
        js(CH_DB),
        js(run)
    )
}

/// The sink's defaults (fit's `mxClickHouseSink`): a `ReplacingMergeTree(_version, _deleted)`
/// versioned by commit time (a snapshot's rows, which have none, 0) and deletes flagged, read
/// with `FINAL`.
fn clickhouse(ch: &Ch, run: &str) -> SinkRun {
    let table = format!("{CH_DB}.{run}");
    ch.query(&format!("CREATE DATABASE IF NOT EXISTS {CH_DB}"));
    ch.query(&format!("DROP TABLE IF EXISTS {table} SYNC"));
    ch.query(&format!(
        "CREATE TABLE {table} (id Int64, v String, n Nullable(Int64), ver Int64, _version UInt64, _deleted UInt8) \
         ENGINE = ReplacingMergeTree(_version, _deleted) ORDER BY id SETTINGS non_replicated_deduplication_window = 1000"
    ));
    let ch2 = ch.clone();
    let ch3 = ch.clone();
    let t2 = table.clone();
    SinkRun {
        name: "clickhouse",
        sink: ch_sink(ch, run),
        read: Box::new(move || {
            let body = ch2.query(&format!(
                "SELECT concat(toString(id), '|', v, '|', ifNull(toString(n), '~'), '|', toString(ver)) \
                 FROM {table} FINAL WHERE _deleted = 0 FORMAT TabSeparatedRaw"
            ));
            lines(body.lines().filter(|l| !l.is_empty()).map(str::to_owned))
        }),
        cleanup: Box::new(move || {
            ch3.query(&format!("DROP TABLE IF EXISTS {t2} SYNC"));
        }),
    }
}

fn redis_prefix(run: &str) -> String {
    format!("akit-mx:{run}:")
}

fn redis_sink(r: &Redis, run: &str) -> String {
    format!(
        r#"{{"module": "redis", "params": {{"address": {}, "mode": "keys", "value": "json", "key": {}}}}}"#,
        js(&r.addr),
        js(&format!("{}{{key}}", redis_prefix(run)))
    )
}

/// The keys of `prefix`, by SCAN.
fn redis_keys(r: &Redis, prefix: &str) -> Vec<String> {
    use akit_sync_redis::resp::Reply;
    let mut out = Vec::new();
    let mut cursor = "0".to_owned();
    loop {
        let rep = r.cmd(&[
            "SCAN",
            &cursor,
            "MATCH",
            &format!("{prefix}*"),
            "COUNT",
            "1000",
        ]);
        let Reply::Array(v) = rep else {
            panic!("SCAN: {rep:?}")
        };
        let [next, keys] = v.as_slice() else {
            panic!("SCAN: {v:?}")
        };
        cursor = next.text_str().unwrap_or_else(|| "0".to_owned());
        if let Reply::Array(ks) = keys {
            out.extend(ks.iter().filter_map(Reply::text_str));
        }
        if cursor == "0" {
            return out;
        }
    }
}

/// A key a row, its JSON, the keys found by SCAN (fit's `mxRedisSink`).
fn redis(r: &Redis, run: &str) -> SinkRun {
    use akit_sync_redis::resp::Reply;
    let prefix = redis_prefix(run);
    let (r2, r3) = (r.clone(), r.clone());
    let (p2, p3) = (prefix.clone(), prefix);
    SinkRun {
        name: "redis",
        sink: redis_sink(r, run),
        read: Box::new(move || {
            let all = redis_keys(&r2, &p2);
            let mut st = State::new();
            for chunk in all.chunks(500) {
                let mut args = vec!["MGET"];
                args.extend(chunk.iter().map(String::as_str));
                let rep = r2.cmd(&args);
                let Reply::Array(vals) = rep else {
                    panic!("MGET: {rep:?}")
                };
                for (k, v) in chunk.iter().zip(vals) {
                    let Some(doc) = v.text_str() else { continue }; // deleted since the SCAN
                    let (id, mut l) = json_line(&doc);
                    if format!("{p2}{id}") != *k {
                        l = format!("{k}: {l}");
                    }
                    st.insert(id, l);
                }
            }
            st
        }),
        cleanup: Box::new(move || {
            for k in redis_keys(&r3, &p3) {
                r3.cmd(&["DEL", &k]);
            }
        }),
    }
}
