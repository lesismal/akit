//! fit's `TestMQTTAuthTLS`, `TestMQTTSubscriptionIDs` and `TestMQTTSCRAM`: the client and the
//! source's test against Mosquitto's password and TLS listeners, the brokers' subscription
//! identifiers, and EMQX's SCRAM authenticator.

use std::sync::Arc;
use std::time::Duration;

use akit_config::sync::Source as SourceConf;
use akit_sync::Registry;
use akit_sync_mqtt::wire::{
    Authenticator, Client, Config, Error, SCRAM_SHA256, SCRAM_SHA512, Subscription, scram,
};
use akit_sync_net::{TlsFiles, tls_config};

use crate::{
    Broker, PASSWORD_ENV, TempDir, VERSIONS, WRONG_ENV, brokers, close, dial, env, guard, name,
    net, publish, send, serial, source_pipeline, start, wait_payloads, warm, wcfg,
};

/// The source `mqtt` of the JSON `params`, as the registry makes it.
fn source(params: &str) -> akit_sync_mqtt::MqttSource {
    let dir = TempDir::new("conf");
    let cfg = source_pipeline(dir.path(), "unused", params, "");
    let SourceConf::Mqtt(c) = &cfg.pipelines[0].source else {
        panic!()
    };
    akit_sync_mqtt::source(c, &Registry::standard()).unwrap()
}

/// fit's `TestMQTTAuthTLS`: the source's test over Mosquitto's password and TLS listeners, and
/// a password refused; the client over TLS, the certificate checked.
#[test]
fn mqtt_auth_tls() {
    let _serial = serial();
    let t = "mqtt_auth_tls";
    let (Some(auth), Some(tls), Some(user), Some(ca), Some(pw), Some(_)) = (
        env(t, "AKIT_SYNC_MQTT_MOSQUITTO_AUTH"),
        env(t, "AKIT_SYNC_MQTT_MOSQUITTO_TLS"),
        env(t, "AKIT_SYNC_MQTT_USER"),
        env(t, "AKIT_SYNC_MQTT_CA"),
        env(t, PASSWORD_ENV),
        env(t, WRONG_ENV),
    ) else {
        return;
    };
    let ctx = guard(Duration::from_secs(2 * 60));
    let b = Broker {
        name: "mosquitto",
        addr: auth.clone(),
    };
    for v in VERSIONS {
        for (addr, with_tls, pw_env, ok) in [
            (&auth, false, PASSWORD_ENV, true),
            (&tls, true, PASSWORD_ENV, true),
            (&auth, false, WRONG_ENV, false),
        ] {
            let mut p = format!(
                r#"{{"servers": [{addr:?}], "client_id": {:?}, "version": {v:?}, "topics": ["akit/#"],
                "username": {user:?}, "password_env": {pw_env:?}"#,
                name("authtls", &b, v)
            );
            if with_tls {
                p.push_str(&format!(
                    r#", "tls": true, "ca_file": {ca:?}, "server_name": "localhost""#
                ));
            }
            p.push('}');
            let r = source(&p).test(&ctx);
            match (ok, &r) {
                (true, Ok(())) => {}
                (false, Err(e))
                    if e.contains("bad user name or password") || e.contains("not authorized") => {}
                _ => panic!("{v} {addr} {ok}: {r:?}"),
            }
        }
    }
    // The client over TLS, the certificate checked.
    let tc = tls_config(&TlsFiles {
        ca_file: ca,
        ..TlsFiles::default()
    })
    .unwrap();
    let mut c = dial(
        Config {
            tls: Some(tc),
            server_name: "localhost".into(),
            username: user,
            password: pw,
            ..wcfg(&tls, "5", &name("tls", &b, "5"))
        },
        &ctx,
    );
    send(&mut c, &ctx, "akit/tls", "");
    c.close();
}

/// fit's `TestMQTTSubscriptionIDs`: both brokers put the identifiers of the subscriptions a
/// message matches on it, on those the session kept while its client was away too, as the
/// source's version 5 needs. Both send a message two subscriptions match twice, each copy with
/// one subscription's identifier, as MQTT 5 lets them (3.3.4).
#[test]
fn mqtt_subscription_ids() {
    let (_serial, bs) = brokers("mqtt_subscription_ids");
    for b in bs {
        eprintln!("mqtt_subscription_ids: {}", b.name);
        let ctx = guard(Duration::from_secs(2 * 60));
        let name = name("subids", &b, "5");
        let cfg = Config {
            clean_start: false,
            session_expiry: Duration::from_secs(60),
            ..wcfg(&b.addr, "5", &format!("{name}-sub"))
        };
        let mut sub = dial(cfg.clone(), &ctx);
        assert!(
            sub.subscription_ids_available(),
            "no subscription identifiers"
        );
        for (f, id) in [("a/#", 7), ("a/+", 9), ("b", 0)] {
            sub.subscribe(
                &ctx,
                &[Subscription {
                    filter: format!("{name}/{f}"),
                    qos: 1,
                    id,
                    ..Subscription::default()
                }],
            )
            .unwrap();
        }
        let mut p = dial(wcfg(&b.addr, "5", &format!("{name}-pub")), &ctx);
        // The copies of a message, one per identifier.
        let copies = |c: &mut Client, topic: &str, ids: &[u32]| {
            let mut got = Vec::new();
            while got.len() < ids.len().max(1) {
                let m = crate::next(c, &ctx, Duration::from_secs(30))
                    .unwrap_or_else(|| panic!("no {topic}"));
                assert!(
                    m.topic == format!("{name}/{topic}") && m.subscription_ids.len() <= 1,
                    "{} {:?}, not {topic} {ids:?}",
                    m.topic,
                    m.subscription_ids
                );
                got.extend(&m.subscription_ids);
                if ids.is_empty() {
                    got.push(0);
                }
            }
            got.sort_unstable();
            if !ids.is_empty() {
                assert_eq!(got, ids, "{topic}");
            }
        };
        for topic in ["a/1", "b"] {
            send(&mut p, &ctx, &format!("{name}/{topic}"), "");
        }
        copies(&mut sub, "a/1", &[7, 9]);
        copies(&mut sub, "b", &[]);
        sub.close();
        send(&mut p, &ctx, &format!("{name}/a/2"), "");
        let mut again = dial(cfg, &ctx);
        copies(&mut again, "a/2", &[7, 9]);
        again.close();
        p.close();
    }
}

/// fit's `TestMQTTSCRAM`: MQTT 5's enhanced authentication by SCRAM-SHA-256 with EMQX's SCRAM
/// authenticator: the client connects, re-authenticates and publishes; a wrong password and
/// another method are refused, an anonymous client too; the source reads with it. EMQX 5.8.6
/// takes a re-authentication's whole exchange and then sends no AUTH of success, ending the
/// connection 5s later (`session_stepdown_request_timeout`): the test takes that as EMQX's, and
/// says so.
#[test]
fn mqtt_scram() {
    let _serial = serial();
    let t = "mqtt_scram";
    let (Some(addr), Some(user), Some(pw)) = (
        env(t, "AKIT_SYNC_MQTT_EMQX_SCRAM"),
        env(t, "AKIT_SYNC_MQTT_USER"),
        env(t, PASSWORD_ENV),
    ) else {
        return;
    };
    let ctx = guard(Duration::from_secs(3 * 60));
    let b = Broker {
        name: "emqx-scram",
        addr: addr.clone(),
    };
    let name = name("scram", &b, "5");
    let auth: Arc<dyn Authenticator> = Arc::new(scram(SCRAM_SHA256, &user, &pw).unwrap());
    let mut cfg = Config {
        username: user.clone(),
        auth: Some(Arc::clone(&auth)),
        timeout: Duration::from_secs(10),
        ..wcfg(&addr, "5", &format!("{name}-pub"))
    };
    let mut p = dial(cfg.clone(), &ctx);
    if let Err(e) = p.reauthenticate(&ctx) {
        assert!(
            matches!(e, Error::Conn(_) | Error::Timeout(_)),
            "re-authenticate: {e}"
        );
        eprintln!("EMQX dropped, or left unanswered, the re-authentication: {e}");
        // A client ID of its own: EMQX refuses the old one for a while (0x85).
        cfg.client_id.push_str("-again");
        p = dial(cfg, &ctx);
    }
    send(&mut p, &ctx, &format!("{name}/x"), "");
    for (method, password) in [(SCRAM_SHA256, "wrong"), (SCRAM_SHA512, pw.as_str())] {
        let bad: Arc<dyn Authenticator> = Arc::new(scram(method, &user, password).unwrap());
        let e = Client::dial(
            &net(),
            Config {
                auth: Some(bad),
                ..wcfg(&addr, "5", &format!("{name}-bad"))
            },
            &ctx,
        )
        .unwrap_err();
        assert!(e.is_auth(), "{method} {password}: {e}");
        // Both refusals are the node's as tests/mqtt.sh sets it up (fit's decision 23): one
        // SCRAM authenticator of SHA-256, which refuses a wrong password and another method.
        let why = if method == SCRAM_SHA256 {
            "a wrong password"
        } else {
            "a method the node does not take"
        };
        eprintln!("{method}, {why}: refused as expected: {e}");
    }
    assert!(
        Client::dial(&net(), wcfg(&addr, "5", &format!("{name}-anon")), &ctx).is_err(),
        "an anonymous client taken"
    );
    let mem = akit_sync::testconn::memory_store(&name);
    mem.reset();
    let dir = TempDir::new(&name);
    let params = format!(
        r#"{{"servers": [{addr:?}], "client_id": {name:?}, "topics": ["{name}/#"], "username": {user:?},
        "password_env": {PASSWORD_ENV:?}, "auth_method": "SCRAM-SHA-256"}}"#
    );
    let rt = start(&source_pipeline(dir.path(), &name, &params, ""), None);
    warm(&mut p, &ctx, &name, &name);
    publish(&mut p, &ctx, &name, 1, 0, 50);
    wait_payloads(&name, 50);
    close(rt);
    p.close();
    mem.reset();
}
