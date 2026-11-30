//! A pipeline through akit's own llm.proxy (fit's I221 `embed` given no `url`): generate's
//! records through `embed` into memory, the transform calling the config's `llm.proxy` API,
//! which relays through a hub to a node, which forwards to a stand-in OpenAI-compatible
//! embeddings API; the three LLM roles of akit on one engine, as `akit run` runs them.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_precision_loss
)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use akit_config::sync::Transform as TransformConf;
use akit_sync::{Ctx, Op, Options, Registry, Value, parse_plain, run_pipeline};
use akit_sync_embed::EmbedTransform;

#[allow(dead_code, unreachable_pub)]
#[path = "../src/tests/stand.rs"]
mod stand;

use stand::{Reply, Req, Stand};

const KEY: &str = "ah-test-key-0123456789";

/// The key the pipeline sends: the tests' environment, as Rust's `set_var` is `unsafe`.
fn env(name: &str) -> Option<String> {
    (name == "EMBED_KEY").then(|| KEY.to_owned())
}

/// A port free now, for llm.proxy's API, whose address embed reads from the config.
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn key_hash(key: &str) -> String {
    akit_roles::linktoken::hex(&akio_crypto::hash::Sha256::digest(key.as_bytes()))
}

/// The LLM roles: a hub, a node with the model `m1` of the stand-in at `upstream`, a proxy
/// whose API listens on `api`.
fn llm(hub: u16, api: u16, upstream: &str) -> String {
    format!(
        r#""llm": {{
          "hub": {{"id": "hub-0000000000000001", "name": "hub",
            "listen": {{"address": "127.0.0.1:{hub}", "node_password": "np", "proxy_password": "pp"}},
            "limits": {{"retry_interval": "200ms"}}}},
          "node": {{"id": "node-0000000000000001", "name": "gpu",
            "peers": [{{"address": "127.0.0.1:{hub}", "password": "np", "role": "hub"}}],
            "limits": {{"retry_interval": "200ms"}},
            "models": [{{"name": "m1", "api": "openai", "base_url": "{upstream}/v1", "upstream": "up-m1", "api_key": "upstream-key"}}]}},
          "proxy": {{"id": "proxy-0000000000000001", "name": "agents",
            "peers": [{{"address": "127.0.0.1:{hub}", "password": "pp", "role": "hub"}}],
            "limits": {{"retry_interval": "200ms"}},
            "api": {{"address": "127.0.0.1:{api}"}},
            "api_keys": [{{"id": "0123456789abcdef", "name": "test", "prefix": "ah-test", "hash": "{}"}}]}}
        }}"#,
        key_hash(KEY)
    )
}

/// A GET of `path` on the proxy's API with the key: its status and body.
fn get(port: u16, path: &str) -> (u16, String) {
    let Ok(mut s) = TcpStream::connect_timeout(
        &format!("127.0.0.1:{port}").parse().unwrap(),
        Duration::from_secs(2),
    ) else {
        return (0, String::new());
    };
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let _ = write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {KEY}\r\nConnection: close\r\n\r\n"
    );
    let mut out = String::new();
    let _ = s.read_to_string(&mut out);
    let status = out
        .split(' ')
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    (status, out)
}

/// The embeddings API behind the node: a text's vector is its length and its first byte.
fn upstream() -> Stand {
    Stand::new(Arc::new(|_, r: &Req| {
        if r.method == "GET" {
            return Reply::Answer(200, Vec::new(), br#"{"object":"list","data":[]}"#.to_vec());
        }
        let v = parse_plain(std::str::from_utf8(&r.body).unwrap_or("")).unwrap_or_default();
        let Some(Value::Array(input)) = v.get("input") else {
            return Reply::status(400, "no input");
        };
        let mut b = String::from(r#"{"object":"list","data":["#);
        for (i, t) in input.iter().enumerate() {
            let Value::String(t) = t else {
                return Reply::status(400, "not a string");
            };
            if i > 0 {
                b.push(',');
            }
            b.push_str(&format!(
                r#"{{"object":"embedding","index":{i},"embedding":[{},{}]}}"#,
                t.len(),
                t.as_bytes()[0]
            ));
        }
        b.push_str("]}");
        Reply::Answer(
            200,
            vec![("Content-Type".into(), "application/json".into())],
            b.into_bytes(),
        )
    }))
}

#[test]
fn pipeline_through_llm_proxy() {
    let up = upstream();
    let (hub, api) = (free_port(), free_port());
    let llm = llm(hub, api, &up.url());
    let roles_doc = format!("{{{llm}}}");
    let roles_conf = akit_config::from_json(&roles_doc, None).unwrap();
    let engine = akio::Engine::builder().client_threads(2).build().unwrap();
    engine.start().unwrap();
    let engine = Arc::new(engine);
    let mut roles = akit_roles::host::Manager::new(
        &[
            akit_llm::hub::HUB,
            akit_llm::node::NODE,
            akit_llm::proxy::PROXY,
        ],
        Arc::clone(&engine),
        None,
    );
    let errs = roles.apply(&roles_conf);
    assert!(errs.is_empty(), "{errs:?}");
    // The proxy lists the node's model once the node has joined the hub.
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let (status, body) = get(api, "/v1/models");
        if status == 200 && body.contains("\"m1\"") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the proxy never listed m1: {status} {body}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    let dir = std::env::temp_dir().join(format!("akit-sync-embed-proxy-{}", std::process::id()));
    let src = format!(
        r#"{{{llm}, "sync": {{"state_dir": {:?}, "pipelines": [{{"name": "p", "mode": "once",
		"source": {{"module": "generate", "params": {{"records": 20}}}},
		"transforms": [{{"module": "embed", "params": {{"model": "m1", "api_key_env": "EMBED_KEY", "fields": ["name"], "batch_records": 8}}}}],
		"sinks": [{{"name": "s", "sink": {{"module": "memory", "params": {{"store": "embed-proxy"}}}}}}]}}]}}}}"#,
        dir.join("state")
    );
    let c = akit_config::from_json(&src, None).unwrap();
    let sync = c.sync.as_ref().unwrap();
    let TransformConf::Embed(e) = &sync.pipelines[0].transforms[0] else {
        panic!()
    };
    assert_eq!(
        e.proxy.as_ref().map(|p| p.address.as_str()),
        Some(format!("127.0.0.1:{api}").as_str())
    );
    let registry =
        Registry::standard()
            .transform_of("embed", |t, reg| match t {
                TransformConf::Embed(c) => Ok(Box::new(EmbedTransform::with_env(c, reg, &env)?)
                    as Box<dyn akit_sync::Transform>),
                other => Err(format!("{:?}", other.name())),
            })
            .engine(Arc::clone(&engine));
    let store = akit_sync::testconn::memory_store("embed-proxy");
    store.reset();
    let opts = Options {
        registry,
        ..Options::default()
    };
    let st = run_pipeline(sync, "p", opts, &Ctx::new()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(st.state, "finished", "{st:?}");
    let recs = store.records();
    assert_eq!(recs.len(), 20);
    for r in &recs {
        if r.op == Some(Op::Delete) {
            continue;
        }
        let Some(Value::String(name)) = r.after.get("name") else {
            panic!("{r:?}")
        };
        let Some(Value::Array(v)) = r.after.get("embedding") else {
            panic!("no vector: {r:?}")
        };
        assert_eq!(
            v,
            &[
                Value::Float(name.len() as f64),
                Value::Float(f64::from(name.as_bytes()[0]))
            ]
        );
    }
    // The node called the model's own name with its own key.
    let posts: Vec<Req> = up
        .requests()
        .into_iter()
        .filter(|r| r.method == "POST")
        .collect();
    assert!(!posts.is_empty());
    for p in &posts {
        assert_eq!(p.target, "/v1/embeddings");
        assert_eq!(p.header("authorization"), "Bearer upstream-key");
        assert!(String::from_utf8_lossy(&p.body).contains(r#""model":"up-m1""#));
    }
    roles.stop(Duration::from_secs(1));
    engine.shutdown();
    engine.wait();
}
