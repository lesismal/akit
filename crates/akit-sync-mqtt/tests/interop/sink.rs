//! fit's `TestMQTTWill`: the sink's will reaches a subscriber once its connection is lost, with
//! its payload and, in version 5, its properties; a sink closed by akit leaves none.

use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use akit_config::sync::SinkModule;
use akit_sync::{Field, Op, Record, Registry, Sink, Value};
use akit_sync_mqtt::wire::Subscription;

use crate::{TempDir, dial, each, guard, name, sync_config, wcfg};

/// Forwards connections to a broker, and cuts them all at once: a connection lost, as the
/// broker sees it.
struct Proxy {
    addr: String,
    conns: Arc<Mutex<Vec<TcpStream>>>,
}

impl Proxy {
    fn new(broker: &str) -> Proxy {
        let ln = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = ln.local_addr().unwrap().to_string();
        let conns = Arc::new(Mutex::new(Vec::new()));
        let cs = Arc::clone(&conns);
        let broker = broker.to_owned();
        std::thread::spawn(move || {
            for c in ln.incoming() {
                let Ok(c) = c else { return };
                let Ok(b) = TcpStream::connect(&broker) else {
                    continue;
                };
                {
                    let mut g = cs.lock().unwrap();
                    g.push(c.try_clone().unwrap());
                    g.push(b.try_clone().unwrap());
                }
                for (mut from, mut to) in [(c.try_clone().unwrap(), b.try_clone().unwrap()), (b, c)]
                {
                    std::thread::spawn(move || {
                        let _ = std::io::copy(&mut from, &mut to);
                        let _ = to.shutdown(Shutdown::Both);
                    });
                }
            }
        });
        Proxy { addr, conns }
    }

    fn cut(&self) {
        for c in self.conns.lock().unwrap().drain(..) {
            let _ = c.shutdown(Shutdown::Both);
        }
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.cut();
    }
}

#[test]
fn mqtt_will() {
    each("mqtt_will", |b, v| {
        let ctx = guard(Duration::from_secs(2 * 60));
        let name = name("will", b, v);
        let mut sub = dial(wcfg(&b.addr, v, &format!("{name}-sub")), &ctx);
        sub.subscribe(
            &ctx,
            &[Subscription {
                filter: format!("{name}/will/#"),
                qos: 1,
                ..Subscription::default()
            }],
        )
        .unwrap();
        let proxy = Proxy::new(&b.addr);
        let dir = TempDir::new(&name);
        let load = |topic: &str| -> Arc<dyn Sink> {
            let mut will =
                format!(r#"{{"topic": "{name}/will/{topic}", "payload": "akit is gone", "qos": 1"#);
            if v == "5" {
                will.push_str(
                    r#", "content_type": "text/plain", "user_properties": {"pipeline": "p"}"#,
                );
            }
            will.push('}');
            let cfg = sync_config(
                dir.path(),
                &format!(
                    r#"{{"name": "p", "source": {{"module": "generate"}},
                    "sinks": [{{"name": "s", "sink": {{"module": "mqtt", "params": {{"servers": [{:?}],
                      "version": {v:?}, "topic": "{name}/data", "will": {will}}}}}}}]}}"#,
                    proxy.addr
                ),
            );
            let SinkModule::Mqtt(c) = &cfg.pipelines[0].sinks[0].sink else {
                panic!()
            };
            let snk: Arc<dyn Sink> =
                Arc::new(akit_sync_mqtt::sink(c, &Registry::standard()).unwrap());
            let mut r = Record::default();
            r.op = Some(Op::Insert);
            r.namespace = "n".into();
            r.after = Value::Map(vec![Field::new("payload", Value::String("x".into()))]);
            snk.write(&ctx, &[Arc::new(r)]).unwrap();
            snk
        };
        let lost = load("lost");
        proxy.cut();
        let m = crate::next(&mut sub, &ctx, Duration::from_secs(30)).expect("no will");
        assert!(
            m.topic == format!("{name}/will/lost")
                && m.payload == b"akit is gone"
                && (v != "5"
                    || m.content_type == "text/plain"
                        && m.user_properties.len() == 1
                        && m.user_properties[0].value == "p"),
            "{m:?}"
        );
        drop(lost);
        drop(load("closed"));
        if let Some(m) = crate::next(&mut sub, &ctx, Duration::from_secs(1)) {
            panic!("a will of a sink closed: {m:?}");
        }
        sub.close();
    });
}
