//! The matrix's servers, as `tests/sync/matrix.sh` (and each family's script) name them in the
//! environment, and the test's own clients of them: the connector crates' wire clients, blocking
//! on the test's threads, every call bounded by its client's timeout.

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use akit_sync::{Ctx, Registry};
use akit_sync_net::Net;

/// How long a statement or a request of the test's own may take.
pub(crate) const TIMEOUT: Duration = Duration::from_secs(120);

pub(crate) fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// Whether a missing server fails the test rather than skips it.
pub(crate) fn required() -> bool {
    env("AKIT_SYNC_INTEROP").as_deref() == Some("required")
}

pub(crate) fn net() -> Net {
    static NET: OnceLock<Net> = OnceLock::new();
    NET.get_or_init(|| Net::own().expect("an engine for the test's clients"))
        .clone()
}

pub(crate) fn ctx() -> Ctx {
    Ctx::new()
}

/// `name=value` pairs, comma separated, in their order.
fn pairs(v: &str) -> Vec<(String, String)> {
    v.split(',')
        .filter_map(|p| p.split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect()
}

/// A JSON string.
pub(crate) fn js(s: &str) -> String {
    let mut b = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => b.push_str("\\\""),
            '\\' => b.push_str("\\\\"),
            '\n' => b.push_str("\\n"),
            c if (c as u32) < 0x20 => b.push_str(&format!("\\u{:04x}", c as u32)),
            c => b.push(c),
        }
    }
    b.push('"');
    b
}

/// A JSON array of strings.
pub(crate) fn ja(v: &[String]) -> String {
    format!(
        "[{}]",
        v.iter().map(|s| js(s)).collect::<Vec<_>>().join(", ")
    )
}

// PostgreSQL.

/// The newest PostgreSQL of `AKIT_SYNC_POSTGRES` (`13=host:port,...`).
#[derive(Clone)]
pub(crate) struct Pg {
    pub(crate) version: String,
    pub(crate) addr: String,
    pub(crate) user: String,
    pub(crate) password: String,
    pub(crate) ca: String,
}

impl Pg {
    pub(crate) fn from_env() -> Option<Pg> {
        let all = pairs(&env("AKIT_SYNC_POSTGRES")?);
        let (version, addr) = all
            .into_iter()
            .max_by_key(|(v, _)| v.parse::<u32>().unwrap_or(0))?;
        Some(Pg {
            version,
            addr,
            user: env("AKIT_SYNC_POSTGRES_USER").unwrap_or_else(|| "akit".into()),
            password: env("AKIT_SYNC_POSTGRES_PASSWORD").unwrap_or_default(),
            ca: env("AKIT_SYNC_POSTGRES_CA").unwrap_or_default(),
        })
    }

    pub(crate) fn connect(&self) -> akit_sync_postgres::wire::Conn {
        use akit_sync_postgres::wire::{Config, Conn, TlsOptions};
        let mut roots = akio::tls::RootCerts::empty();
        roots
            .add_pem(&std::fs::read(&self.ca).expect("the PostgreSQL CA"))
            .expect("the PostgreSQL CA's PEM");
        let cfg = Config {
            address: self.addr.clone(),
            user: self.user.clone(),
            password: self.password.clone(),
            database: "akit".into(),
            tls: TlsOptions {
                roots: Some(roots),
                ..TlsOptions::default()
            },
            timeout: TIMEOUT,
            ..Config::default()
        };
        Conn::connect(&net(), &ctx(), cfg).expect("a connection to PostgreSQL")
    }

    /// The connectors' connection params.
    pub(crate) fn params(&self) -> String {
        format!(
            r#""address": {}, "user": {}, "password_env": "AKIT_SYNC_POSTGRES_PASSWORD", "database": "akit", "ca_file": {}"#,
            js(&self.addr),
            js(&self.user),
            js(&self.ca)
        )
    }
}

/// Runs `sql` with the simple protocol, failing the test on an error.
pub(crate) fn pg_exec(c: &mut akit_sync_postgres::wire::Conn, sql: &str) {
    c.simple_query(sql).unwrap_or_else(|e| panic!("{sql}: {e}"));
}

/// A query's first column, as text, each row a line.
pub(crate) fn pg_lines(c: &mut akit_sync_postgres::wire::Conn, sql: &str) -> Vec<String> {
    let res = c.simple_query(sql).unwrap_or_else(|e| panic!("{sql}: {e}"));
    res.iter()
        .flat_map(|r| r.rows.iter())
        .filter_map(|row| row.first().cloned().flatten())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .collect()
}

// MySQL and its protocol (TiDB, Doris).

/// MySQL 8.4 of `AKIT_SYNC_MYSQL` (`mysql84=host:port,...`), or its last server.
#[derive(Clone)]
pub(crate) struct My {
    pub(crate) name: String,
    pub(crate) addr: String,
    pub(crate) password: String,
    pub(crate) ca: String,
}

impl My {
    pub(crate) fn from_env() -> Option<My> {
        let all = pairs(&env("AKIT_SYNC_MYSQL")?);
        let (name, addr) = all
            .iter()
            .find(|(n, _)| n == "mysql84")
            .or_else(|| all.last())
            .cloned()?;
        Some(My {
            name,
            addr,
            password: env("AKIT_SYNC_MYSQL_PASSWORD").unwrap_or_default(),
            ca: env("AKIT_SYNC_MYSQL_CA").unwrap_or_default(),
        })
    }

    /// MySQL 5.7 is dialled without TLS, as its interop tests do (its RSA certificates).
    fn tls(&self) -> bool {
        self.name != "mysql57"
    }

    pub(crate) fn root(&self) -> akit_sync_mysql::wire::Conn {
        let tls = self.tls().then(|| {
            let mut roots = akio::tls::RootCerts::empty();
            roots
                .add_pem(&std::fs::read(&self.ca).expect("the MySQL CA"))
                .expect("the MySQL CA's PEM");
            akio::tls::ClientConfig::builder()
                .roots(roots)
                .build()
                .expect("a TLS config")
        });
        my_dial(akit_sync_mysql::wire::Config {
            address: self.addr.clone(),
            user: "root".into(),
            password: self.password.clone(),
            tls,
            timeout: TIMEOUT,
            ..akit_sync_mysql::wire::Config::default()
        })
    }

    pub(crate) fn params(&self) -> String {
        let mut p = format!(
            r#""address": {}, "username": "root", "password_env": "AKIT_SYNC_MYSQL_PASSWORD""#,
            js(&self.addr)
        );
        if self.tls() {
            p.push_str(&format!(r#", "tls": true, "ca_file": {}"#, js(&self.ca)));
        }
        p
    }
}

pub(crate) fn my_dial(cfg: akit_sync_mysql::wire::Config) -> akit_sync_mysql::wire::Conn {
    let what = cfg.address.clone();
    akit_sync_mysql::wire::Conn::dial(&net(), cfg, &ctx())
        .unwrap_or_else(|e| panic!("a connection to {what}: {e}"))
}

pub(crate) fn my_exec(
    c: &mut akit_sync_mysql::wire::Conn,
    q: &str,
    args: &[akit_sync_mysql::wire::Param<'_>],
) -> Result<(), String> {
    c.exec(q, args).map(|_| ()).map_err(|e| format!("{q}: {e}"))
}

/// A query's first column, as text, each row a line.
pub(crate) fn my_lines(c: &mut akit_sync_mysql::wire::Conn, q: &str) -> Vec<String> {
    use akit_sync_mysql::wire::Value;
    let mut rows = c.query(q, &[]).unwrap_or_else(|e| panic!("{q}: {e}"));
    let mut out = Vec::new();
    while rows.next_row().unwrap_or_else(|e| panic!("{q}: {e}")) {
        out.push(match rows.value(0) {
            Some(Value::Bytes(b)) => String::from_utf8_lossy(b).into_owned(),
            Some(Value::Int(n)) => n.to_string(),
            Some(Value::Uint(n)) => n.to_string(),
            other => format!("{other:?}"),
        });
    }
    let _ = rows.close();
    out
}

// MongoDB.

/// The newest replica set of `AKIT_SYNC_MONGO_<version>`.
#[derive(Clone)]
pub(crate) struct Mongo {
    pub(crate) uri: String,
    pub(crate) ca: Option<String>,
}

impl Mongo {
    pub(crate) fn from_env() -> Option<Mongo> {
        let uri = ["9", "8", "7", "6"]
            .iter()
            .find_map(|v| env(&format!("AKIT_SYNC_MONGO_{v}")))?;
        Some(Mongo {
            uri,
            ca: env("AKIT_SYNC_MONGO_CA"),
        })
    }

    pub(crate) fn client(&self) -> akit_sync_mongo::wire::Client {
        let mut o = akit_sync_mongo::wire::parse_uri(&self.uri).expect("the MongoDB URI");
        o.timeout = TIMEOUT;
        if let Some(ca) = &self.ca {
            o.tls = Some(akit_sync_mongo::wire::Tls {
                ca_file: ca.clone(),
                ..akit_sync_mongo::wire::Tls::default()
            });
        }
        akit_sync_mongo::wire::Client::new(net(), o).expect("a MongoDB client")
    }

    /// The connectors' connection params: the password out of the URI, read from
    /// `AKIT_SYNC_MONGO_PASSWORD`; TLS with the CA when there is one.
    pub(crate) fn params(&self) -> String {
        let (scheme, rest) = self.uri.split_once("://").expect("a MongoDB URI");
        let at = rest.rfind('@').expect("a MongoDB URI with a user");
        let user = rest[..at].split_once(':').map_or(&rest[..at], |(u, _)| u);
        let hosts = &rest[at + 1..];
        let mut p = format!(
            r#""uri": {}, "username": {}, "password_env": "AKIT_SYNC_MONGO_PASSWORD""#,
            js(&format!("{scheme}://{hosts}")),
            js(user)
        );
        if let Some(ca) = &self.ca {
            p.push_str(&format!(r#", "tls": true, "ca_file": {}"#, js(ca)));
        }
        p
    }
}

/// Runs a command, its write errors an error.
pub(crate) fn mongo_run(
    c: &akit_sync_mongo::wire::Client,
    db: &str,
    cmd: &akit_sync_mongo::wire::D,
) -> Result<(), String> {
    let r = c
        .run(&ctx(), None, db, cmd, &[])
        .map_err(|e| format!("{}: {e}", cmd.0.first().map_or("", |e| e.key.as_str())))?;
    if let Some(we) = akit_sync_mongo::wire::Raw(&r).lookup("writeErrors") {
        return Err(format!("write errors: {we:?}"));
    }
    Ok(())
}

/// A collection's documents, as plain JSON.
pub(crate) fn mongo_docs(c: &akit_sync_mongo::wire::Client, db: &str, coll: &str) -> Vec<String> {
    use akit_sync_mongo::doc;
    use akit_sync_mongo::wire::{CursorOptions, Raw};
    let ctx = ctx();
    let mut cur = c
        .cursor(
            &ctx,
            None,
            db,
            &doc! {"find" => coll, "sort" => doc!{"_id" => 1i32}},
            CursorOptions::default(),
        )
        .unwrap_or_else(|e| panic!("find {db}.{coll}: {e}"));
    let mut out = Vec::new();
    while let Some(d) = cur
        .next(&ctx, None)
        .unwrap_or_else(|e| panic!("find {db}.{coll}: {e}"))
    {
        out.push(Raw(d.0).to_string());
    }
    out
}

// Elasticsearch.

#[derive(Clone)]
pub(crate) struct Es {
    pub(crate) url: String,
    pub(crate) ca: Option<String>,
    pub(crate) password: bool,
}

impl Es {
    pub(crate) fn from_env() -> Option<Es> {
        Some(Es {
            url: env("AKIT_SYNC_ES_URL")?,
            ca: env("AKIT_SYNC_ES_CA"),
            password: env("AKIT_SYNC_ES_PASSWORD").is_some(),
        })
    }

    pub(crate) fn params(&self) -> String {
        let mut p = format!(r#""urls": [{}]"#, js(&self.url));
        if self.password {
            p.push_str(r#", "username": "elastic", "password_env": "AKIT_SYNC_ES_PASSWORD""#);
        }
        if let Some(ca) = &self.ca {
            p.push_str(&format!(r#", "ca_file": {}"#, js(ca)));
        }
        p
    }

    fn conn(&self) -> akit_sync_elasticsearch::Conn {
        let mut p = akit_sync_elasticsearch::ConnParams {
            urls: vec![self.url.clone()],
            timeout: TIMEOUT,
            ..akit_sync_elasticsearch::ConnParams::default()
        };
        if self.password {
            p.username = "elastic".into();
            p.password_env = "AKIT_SYNC_ES_PASSWORD".into();
        }
        if let Some(ca) = &self.ca {
            p.ca_file.clone_from(ca);
        }
        akit_sync_elasticsearch::Conn::new(&p, None).expect("an Elasticsearch client")
    }

    pub(crate) fn call(&self, method: akio_http::Method, path: &str, body: &str) -> (u16, String) {
        let r = self
            .conn()
            .send(
                &ctx(),
                method,
                path,
                "",
                body.as_bytes(),
                "application/json",
            )
            .unwrap_or_else(|e| panic!("{path}: {e}"));
        (r.status, String::from_utf8_lossy(&r.body).into_owned())
    }

    /// An index's documents: their ids and sources, after a refresh.
    pub(crate) fn docs(&self, index: &str) -> Vec<(String, String)> {
        self.call(akio_http::Method::Post, &format!("/{index}/_refresh"), "");
        let (status, body) = self.call(
            akio_http::Method::Post,
            &format!("/{index}/_search"),
            r#"{"size": 10000, "query": {"match_all": {}}}"#,
        );
        assert_eq!(status, 200, "search {index}: {body}");
        let v = akit_config::value::parse(&body).expect("a search's JSON");
        let mut out = Vec::new();
        if let Some(akit_config::value::Value::Array(hits)) =
            v.get("hits").and_then(|h| h.get("hits"))
        {
            for h in hits {
                let id = match h.get("_id") {
                    Some(akit_config::value::Value::String(s)) => s.clone(),
                    _ => String::new(),
                };
                let src = h.get("_source").map(json_text).unwrap_or_default();
                out.push((id, src));
            }
        }
        out
    }
}

/// A parsed JSON value written again.
pub(crate) fn json_text(v: &akit_config::value::Value) -> String {
    use akit_config::value::Value;
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.clone(),
        Value::String(s) => js(s),
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(json_text).collect::<Vec<_>>().join(",")
        ),
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter()
                .map(|(k, v)| format!("{}:{}", js(k), json_text(v)))
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}

// ClickHouse.

#[derive(Clone)]
pub(crate) struct Ch {
    pub(crate) url: String,
    pub(crate) user: String,
    pub(crate) password: bool,
}

impl Ch {
    pub(crate) fn from_env() -> Option<Ch> {
        Some(Ch {
            url: env("AKIT_SYNC_CH_URL")?,
            user: env("AKIT_SYNC_CH_USER").unwrap_or_else(|| "default".into()),
            password: env("AKIT_SYNC_CH_PASSWORD").is_some(),
        })
    }

    pub(crate) fn params(&self) -> String {
        let mut p = format!(
            r#""urls": [{}], "username": {}"#,
            js(&self.url),
            js(&self.user)
        );
        if self.password {
            p.push_str(r#", "password_env": "AKIT_SYNC_CH_PASSWORD""#);
        }
        p
    }

    /// Runs `sql`, its answer's body.
    pub(crate) fn query(&self, sql: &str) -> String {
        let p = akit_config::sync::ClickHouseConn {
            urls: vec![self.url.clone()],
            username: self.user.clone(),
            password_env: if self.password {
                "AKIT_SYNC_CH_PASSWORD".into()
            } else {
                String::new()
            },
            timeout: TIMEOUT,
            ..akit_config::sync::ClickHouseConn::default()
        };
        let c = akit_sync_clickhouse::Conn::new(&p, None).expect("a ClickHouse client");
        let b = c
            .send(&ctx(), &Default::default(), sql.as_bytes())
            .unwrap_or_else(|e| panic!("{sql}: {e}"));
        String::from_utf8_lossy(&b).into_owned()
    }
}

// Redis.

#[derive(Clone)]
pub(crate) struct Redis {
    pub(crate) addr: String,
}

impl Redis {
    pub(crate) fn from_env() -> Option<Redis> {
        let a = env("AKIT_SYNC_REDIS_ADDRS")?;
        Some(Redis {
            addr: a.split(',').next()?.to_owned(),
        })
    }

    /// Runs a command on a connection of its own.
    pub(crate) fn cmd(&self, args: &[&str]) -> akit_sync_redis::resp::Reply {
        let c = akit_config::from_json(
            &format!(
                r#"{{"sync": {{"state_dir": "x", "pipelines": [{{"name": "p", "source": {{"module": "generate"}},
                "sinks": [{{"name": "s", "sink": {{"module": "redis", "params": {{"address": {}}}}}}}]}}]}}}}"#,
                js(&self.addr)
            ),
            None,
        )
        .expect("a redis config");
        let Some(akit_config::sync::SinkModule::Redis(s)) = c
            .sync
            .as_ref()
            .and_then(|s| s.pipelines.first())
            .and_then(|p| p.sinks.first())
            .map(|s| &s.sink)
        else {
            panic!("not a redis sink")
        };
        let opts = akit_sync_redis::options(&s.conn).expect("redis options");
        let reg = Registry::standard();
        let dialer = akit_sync_redis::dialer(&s.conn, &reg).expect("a redis dialer");
        let ctx = ctx();
        let until = Instant::now() + Duration::from_secs(30);
        let t = dialer.dial(&ctx, until).expect("a redis connection");
        let mut c = akit_sync_redis::client::Client::handshake(t, &opts, &ctx, until)
            .expect("a redis handshake");
        c.run(&ctx, until, &akit_sync_redis::client::args(args))
            .unwrap_or_else(|e| panic!("{args:?}: {e}"))
    }
}

// Kafka.

pub(crate) fn kafka_brokers() -> Option<Vec<String>> {
    Some(
        env("AKIT_SYNC_KAFKA_BROKERS")?
            .split(',')
            .map(str::to_owned)
            .collect(),
    )
}

pub(crate) fn kafka_client(brokers: &[String]) -> akit_sync_kafka::wire::Client {
    akit_sync_kafka::wire::Client::new(
        akit_sync_kafka::wire::Config {
            brokers: brokers.to_vec(),
            ..akit_sync_kafka::wire::Config::default()
        },
        net(),
    )
    .expect("a Kafka client")
}

/// Makes a topic of `partitions` with replication factor `rf`.
pub(crate) fn kafka_topic(c: &akit_sync_kafka::wire::Client, name: &str, partitions: i32, rf: i16) {
    c.create_topics(
        &ctx(),
        Duration::from_secs(30),
        &[akit_sync_kafka::wire::TopicSpec {
            name: name.to_owned(),
            partitions,
            replication_factor: rf,
            configs: std::collections::BTreeMap::new(),
        }],
    )
    .unwrap_or_else(|e| panic!("the topic {name}: {e}"));
}

// RabbitMQ.

#[derive(Clone)]
pub(crate) struct Rabbit {
    pub(crate) name: String,
    pub(crate) addr: String,
    pub(crate) user: String,
    pub(crate) password: String,
}

impl Rabbit {
    pub(crate) fn from_env() -> Option<Rabbit> {
        let (name, addr) = pairs(&env("AKIT_SYNC_RABBITMQ_ADDRS")?)
            .into_iter()
            .next()?;
        Some(Rabbit {
            name,
            addr,
            user: env("AKIT_SYNC_RABBITMQ_USER").unwrap_or_else(|| "akit".into()),
            password: env("AKIT_SYNC_RABBITMQ_PASSWORD").unwrap_or_default(),
        })
    }

    pub(crate) fn conn(&self) -> akit_sync_rabbitmq::wire::Conn {
        let cfg = akit_sync_rabbitmq::wire::Config {
            addrs: vec![self.addr.clone()],
            username: self.user.clone(),
            password: self.password.clone(),
            timeout: TIMEOUT,
            ..akit_sync_rabbitmq::wire::Config::default()
        };
        let mut c = akit_sync_rabbitmq::wire::Conn::dial(&net(), &cfg, &ctx())
            .expect("a RabbitMQ connection");
        c.confirm_select(&ctx()).expect("confirms");
        c
    }
}

// NATS.

#[derive(Clone)]
pub(crate) struct Nats {
    pub(crate) name: String,
    pub(crate) servers: Vec<String>,
    pub(crate) user: String,
    pub(crate) password: String,
}

impl Nats {
    pub(crate) fn from_env() -> Option<Nats> {
        let (v, s) = ["211", "210"]
            .iter()
            .find_map(|v| env(&format!("AKIT_SYNC_NATS_{v}")).map(|s| (*v, s)))?;
        Some(Nats {
            name: format!("nats{v}"),
            servers: s.split(',').map(str::to_owned).collect(),
            user: env("AKIT_SYNC_NATS_USER").unwrap_or_else(|| "akit".into()),
            password: env("AKIT_SYNC_NATS_PASSWORD").unwrap_or_default(),
        })
    }

    pub(crate) fn client(&self) -> akit_sync_nats::wire::Client {
        let cfg = akit_sync_nats::wire::Config {
            servers: self.servers.clone(),
            user: self.user.clone(),
            password: self.password.clone(),
            ..akit_sync_nats::wire::Config::default()
        };
        akit_sync_nats::wire::Client::dial(&net(), cfg, &ctx()).expect("a NATS client")
    }
}

// Pulsar.

/// A Pulsar standalone: the newest of `AKIT_SYNC_PULSAR_4_URL` and `_3_URL`, with its admin API
/// (`_ADMIN`).
#[derive(Clone)]
pub(crate) struct Pulsar {
    pub(crate) name: String,
    pub(crate) url: String,
    pub(crate) admin: String,
}

impl Pulsar {
    pub(crate) fn from_env() -> Option<Pulsar> {
        ["4", "3"].iter().find_map(|v| {
            Some(Pulsar {
                name: format!("pulsar{v}"),
                url: env(&format!("AKIT_SYNC_PULSAR_{v}_URL"))?,
                admin: env(&format!("AKIT_SYNC_PULSAR_{v}_ADMIN"))?,
            })
        })
    }

    pub(crate) fn client(&self) -> akit_sync_pulsar::wire::Client {
        let cfg = akit_sync_pulsar::wire::Config {
            url: self.url.clone(),
            request_timeout: TIMEOUT,
            ..akit_sync_pulsar::wire::Config::default()
        };
        akit_sync_pulsar::wire::Client::new(cfg, net()).expect("a Pulsar client")
    }

    /// `method path` on the admin API, with a JSON `body`; the status. A plain HTTP/1.1 request
    /// of the test's own, its socket's reads and writes bounded.
    pub(crate) fn admin(&self, method: &str, path: &str, body: &str) -> u16 {
        use std::io::{Read, Write};
        let host = self
            .admin
            .trim_start_matches("http://")
            .trim_end_matches('/');
        let mut s = std::net::TcpStream::connect(host)
            .unwrap_or_else(|e| panic!("Pulsar's admin API at {host}: {e}"));
        s.set_read_timeout(Some(TIMEOUT)).expect("a read timeout");
        s.set_write_timeout(Some(TIMEOUT)).expect("a write timeout");
        write!(
            s,
            "{method} {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap_or_else(|e| panic!("{method} {path}: {e}"));
        let mut resp = String::new();
        let _ = s.read_to_string(&mut resp);
        resp.split(' ')
            .nth(1)
            .and_then(|c| c.parse().ok())
            .unwrap_or_else(|| panic!("{method} {path}: {resp}"))
    }
}

// MQTT.

/// An MQTT broker: Mosquitto (`AKIT_SYNC_MQTT_MOSQUITTO`) and EMQX (`AKIT_SYNC_MQTT_EMQX`), each
/// set one a source of the matrix, anonymous (fit's `mqttBrokers`).
#[derive(Clone)]
pub(crate) struct Mqtt {
    pub(crate) name: String,
    pub(crate) addr: String,
}

impl Mqtt {
    pub(crate) fn from_env() -> Vec<Mqtt> {
        [
            ("mosquitto", "AKIT_SYNC_MQTT_MOSQUITTO"),
            ("emqx", "AKIT_SYNC_MQTT_EMQX"),
        ]
        .iter()
        .filter_map(|(name, var)| {
            env(var).map(|addr| Mqtt {
                name: (*name).to_owned(),
                addr,
            })
        })
        .collect()
    }

    /// A client of `id`: a clean session, or one kept for `expiry` when not `clean`.
    pub(crate) fn dial(
        &self,
        id: &str,
        clean: bool,
        expiry: Duration,
    ) -> akit_sync_mqtt::wire::Client {
        let cfg = akit_sync_mqtt::wire::Config {
            address: self.addr.clone(),
            client_id: id.to_owned(),
            clean_start: clean,
            session_expiry: expiry,
            timeout: TIMEOUT,
            ..akit_sync_mqtt::wire::Config::default()
        };
        akit_sync_mqtt::wire::Client::dial(&net(), cfg, &ctx())
            .unwrap_or_else(|e| panic!("MQTT at {}: {e}", self.addr))
    }
}

// SQL Server.

#[derive(Clone)]
pub(crate) struct Mssql {
    pub(crate) name: String,
    pub(crate) addr: String,
    pub(crate) password: String,
    pub(crate) ca: String,
}

/// The database the matrix's SQL Server tables are in, CDC on.
pub(crate) const MSSQL_DB: &str = "akit_mx";

impl Mssql {
    pub(crate) fn from_env() -> Option<Mssql> {
        let all = pairs(&env("AKIT_SYNC_MSSQL")?);
        let (name, addr) = all
            .iter()
            .find(|(n, _)| n == "2022")
            .or_else(|| all.first())
            .cloned()?;
        Some(Mssql {
            name,
            addr,
            password: env("AKIT_SYNC_MSSQL_PASSWORD").unwrap_or_default(),
            ca: env("AKIT_SYNC_MSSQL_CA").unwrap_or_default(),
        })
    }

    pub(crate) fn dial(&self, database: &str, encrypt: bool) -> akit_sync_mssql::wire::Conn {
        use akit_sync_mssql::wire::{Config, Conn, Encrypt};
        let cfg = Config {
            address: self.addr.clone(),
            user: "sa".into(),
            password: self.password.clone(),
            database: database.to_owned(),
            server_name: "localhost".into(),
            encrypt: if encrypt { Encrypt::On } else { Encrypt::Off },
            tls: if encrypt {
                akit_sync_net::TlsFiles {
                    ca_file: self.ca.clone(),
                    ..akit_sync_net::TlsFiles::default()
                }
            } else {
                akit_sync_net::TlsFiles::default()
            },
            timeout: TIMEOUT,
            ..Config::default()
        };
        Conn::dial(&net(), &cfg, &ctx()).expect("a SQL Server connection")
    }

    pub(crate) fn exec(c: &mut akit_sync_mssql::wire::Conn, sql: &str) -> Result<(), String> {
        c.exec(&ctx(), sql, &[])
            .map(|_| ())
            .map_err(|e| format!("{sql}: {e}"))
    }

    /// The matrix's database with CDC on and its capture job polling every second, made once.
    pub(crate) fn database(&self) {
        static MADE: OnceLock<()> = OnceLock::new();
        MADE.get_or_init(|| {
            let mut c = self.dial("master", true);
            let db = MSSQL_DB;
            Mssql::exec(
                &mut c,
                &format!("IF DB_ID(N'{db}') IS NULL CREATE DATABASE [{db}]"),
            )
            .unwrap_or_else(|e| panic!("{e}"));
            Mssql::exec(
                &mut c,
                &format!("ALTER DATABASE [{db}] SET ALLOW_SNAPSHOT_ISOLATION ON"),
            )
            .unwrap_or_else(|e| panic!("{e}"));
            let mut d = self.dial(db, true);
            let (_, rows) = d
                .query_all(&ctx(), "SELECT is_cdc_enabled FROM sys.databases WHERE name = DB_NAME()", &[])
                .unwrap_or_else(|e| panic!("is_cdc_enabled: {e}"));
            let on = matches!(
                rows.first().and_then(|r| r.first()),
                Some(akit_sync_mssql::wire::Value::Bool(true))
            );
            if !on {
                Mssql::exec(&mut d, "EXEC sys.sp_cdc_enable_db").unwrap_or_else(|e| panic!("{e}"));
            }
            // The capture job, polling every second (fit's mssqlCapture).
            let _ = Mssql::exec(
                &mut d,
                "EXEC sys.sp_cdc_add_job @job_type = N'capture', @pollinginterval = 1, @start_job = 1",
            );
            let _ = Mssql::exec(
                &mut d,
                "EXEC sys.sp_cdc_change_job @job_type = N'capture', @pollinginterval = 1",
            );
            // Not stopped and started here: sp_cdc_stop_job returns before the job stops, so a
            // start right after it can find the job still running, and leave none; a source waits
            // for the job's first capture instead (sources::mssql).
        });
    }
}

// Doris.

#[derive(Clone)]
pub(crate) struct Doris {
    pub(crate) addr: String,
}

impl Doris {
    pub(crate) fn from_env() -> Option<Doris> {
        Some(Doris {
            addr: env("AKIT_SYNC_DORIS_ADDR")?,
        })
    }

    pub(crate) fn conn(&self) -> akit_sync_mysql::wire::Conn {
        my_dial(akit_sync_mysql::wire::Config {
            address: self.addr.clone(),
            user: "root".into(),
            timeout: TIMEOUT,
            ..akit_sync_mysql::wire::Config::default()
        })
    }
}

/// The servers the matrix's sinks write to; every one is needed.
#[derive(Clone)]
pub(crate) struct Sinks {
    pub(crate) pg: Pg,
    pub(crate) my: My,
    pub(crate) mongo: Mongo,
    pub(crate) es: Es,
    pub(crate) ch: Ch,
    pub(crate) redis: Redis,
}

impl Sinks {
    /// The sinks' servers, or what is missing.
    pub(crate) fn from_env() -> Result<Sinks, String> {
        let miss = |what: &str| format!("no {what} for the sinks");
        Ok(Sinks {
            pg: Pg::from_env().ok_or_else(|| miss("PostgreSQL (AKIT_SYNC_POSTGRES)"))?,
            my: My::from_env().ok_or_else(|| miss("MySQL (AKIT_SYNC_MYSQL)"))?,
            mongo: Mongo::from_env().ok_or_else(|| miss("MongoDB (AKIT_SYNC_MONGO_8)"))?,
            es: Es::from_env().ok_or_else(|| miss("Elasticsearch (AKIT_SYNC_ES_URL)"))?,
            ch: Ch::from_env().ok_or_else(|| miss("ClickHouse (AKIT_SYNC_CH_URL)"))?,
            redis: Redis::from_env().ok_or_else(|| miss("Redis (AKIT_SYNC_REDIS_ADDRS)"))?,
        })
    }
}

/// Shared by a source's run and its cleanup.
pub(crate) type Shared<T> = Arc<std::sync::Mutex<T>>;
