//! The matrix's pipelines checked against akit's registry without servers, in every test run:
//! each source's config, with its transforms, into every sink, as the matrix builds them, so
//! that a connector's renamed or refused field shows here, not only on the benchmark host.

use super::servers::{
    Ch, Doris, Es, Mongo, Mqtt, Mssql, My, Nats, Pg, Pulsar, Rabbit, Redis, Sinks, js,
};
use super::sinks;
use super::sources;

/// Servers of no host, every option the matrix's scripts give set: a CA file that exists,
/// passwords from a variable every environment has.
fn sinks_offline(ca: &str) -> Sinks {
    Sinks {
        pg: Pg {
            version: "17".into(),
            addr: "127.0.0.1:1".into(),
            user: "akit".into(),
            password: String::new(),
            ca: ca.into(),
        },
        my: My {
            name: "mysql84".into(),
            addr: "127.0.0.1:2".into(),
            password: String::new(),
            ca: ca.into(),
        },
        mongo: Mongo {
            uri: "mongodb://akit:pw@localhost:3,localhost:4/?replicaSet=rs8".into(),
            ca: Some(ca.into()),
        },
        es: Es {
            url: "http://127.0.0.1:5".into(),
            ca: None,
            password: true,
        },
        ch: Ch {
            url: "http://127.0.0.1:6".into(),
            user: "default".into(),
            password: true,
        },
        redis: Redis {
            addr: "127.0.0.1:7".into(),
        },
    }
}

#[test]
fn matrix_configs_check() {
    let dir = std::env::temp_dir().join(format!("akit-mx-configs-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ca = dir.join("ca.pem");
    let (cert, _) = akio_x509::generate_simple_self_signed(["localhost"]).unwrap();
    std::fs::write(&ca, cert.to_pem()).unwrap();
    let ca = ca.display().to_string();
    let s = sinks_offline(&ca);
    let run = "mx_check_1";
    let brokers = vec!["127.0.0.1:8".to_owned()];
    let tidb = sources::Tidb {
        addr: "127.0.0.1:9".into(),
        container: "c".into(),
        cdc_kafka: "k:9092".into(),
        brokers: brokers.clone(),
    };
    let rabbit = Rabbit {
        name: "41".into(),
        addr: "127.0.0.1:10".into(),
        user: "akit".into(),
        password: String::new(),
    };
    let nats = Nats {
        name: "nats211".into(),
        servers: vec!["127.0.0.1:11".into()],
        user: "akit".into(),
        password: String::new(),
    };
    let mssql = Mssql {
        name: "2022".into(),
        addr: "127.0.0.1:12".into(),
        password: String::new(),
        ca: ca.clone(),
    };
    let doris = Doris {
        addr: "127.0.0.1:13".into(),
    };
    let pulsar = Pulsar {
        name: "pulsar4".into(),
        url: "pulsar://127.0.0.1:14".into(),
        admin: "http://127.0.0.1:15".into(),
    };
    let mqtt = Mqtt {
        name: "mosquitto".into(),
        addr: "127.0.0.1:16".into(),
    };
    let sources = [
        ("postgres", sources::pg_source(&s.pg, run), "[]"),
        ("mysql", sources::my_source(&s.my, run), "[]"),
        (
            "mongo",
            sources::mongo_source(&s.mongo, run),
            r#"[{"module": "fields", "params": {"rename": {"_id": "id"}}}]"#,
        ),
        ("tidb", sources::tidb_source(&tidb, run, "t"), "[]"),
        ("kafka", sources::kafka_source(&brokers, "t"), "[]"),
        (
            "rabbitmq",
            sources::rabbit_source(&rabbit, "q"),
            r#"[{"module": "key", "params": {"fields": ["id"]}}]"#,
        ),
        (
            "nats",
            sources::nats_source(&nats, "MX"),
            r#"[{"module": "key", "params": {"fields": ["id"]}}]"#,
        ),
        (
            "pulsar",
            sources::pulsar_source(&pulsar, "persistent://public/default/t"),
            r#"[{"module": "key", "params": {"fields": ["id"]}}]"#,
        ),
        (
            "mqtt",
            sources::mqtt_source(&mqtt, run, "akit-mx/t"),
            r#"[{"module": "key", "params": {"fields": ["id"]}}]"#,
        ),
        ("mssql", sources::mssql_source(&mssql, run), "[]"),
        (
            "doris",
            sources::doris_source(&doris, "akit_mx.t"),
            r#"[{"module": "fields", "params": {"drop": ["deleted"]}}]"#,
        ),
    ];
    let sinks: Vec<String> = sinks::configs(&s, run)
        .into_iter()
        .enumerate()
        .map(|(i, c)| format!(r#"{{"name": "s{i}", "sink": {c}}}"#))
        .collect();
    let reg = akit::sync_registry();
    let mut bad = Vec::new();
    for (name, src, transforms) in &sources {
        // Every connector's password from a variable every environment has.
        let text = format!(
            r#"{{"sync": {{"state_dir": {}, "pipelines": [{{"name": "p", "on_error": "stop", "checkpoint_interval": "1ms",
                "queue": {{"max_records": 50}}, "source": {src}, "transforms": {transforms}, "sinks": [{}]}}]}}}}"#,
            js(&dir.display().to_string()),
            sinks.join(", ")
        );
        let text = regex_env(&text);
        match akit_config::from_json(&text, None) {
            Err(e) => bad.push(format!("{name}: {e:?}")),
            Ok(c) => {
                if let Err(e) = akit_sync::check(c.sync.as_ref(), &reg) {
                    bad.push(format!("{name}: {e:?}"));
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    // Every family the matrix knows has a source here.
    for family in sources::FAMILIES {
        assert!(sources.iter().any(|(n, _, _)| n == family), "{family}");
    }
}

/// `"password_env": "AKIT_SYNC_..."` made `"password_env": "PATH"`.
fn regex_env(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    let key = r#""password_env": ""#;
    while let Some(i) = rest.find(key) {
        out.push_str(&rest[..i + key.len()]);
        rest = &rest[i + key.len()..];
        let end = rest.find('"').unwrap_or(rest.len());
        out.push_str("PATH");
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}
