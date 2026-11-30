//! fit's `TestMQTTAcrossKills`, `TestMQTTQoS2Once`, `TestMQTTSinkAndJob`,
//! `TestMQTTUnsubscribe` and `TestMQTTRewrite`: the source `mqtt` in pipelines against the
//! brokers, killed, stopped and restarted, its session keeping what it had not written.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::Duration;

use akit_sync::{Options, Point, run_pipeline};

use crate::{
    Broker, Rand, TempDir, close, dial, each, env, guard, name, payloads, publish, registry, seed,
    send, serial, source_pipeline, start, sync_config, wait_payload, wait_payloads, warm, wcfg,
};

fn params(b: &Broker, id: &str, v: &str, topics: &[String], more: &str) -> String {
    let topics: Vec<String> = topics.iter().map(|t| format!("{t:?}")).collect();
    format!(
        r#"{{"servers": [{:?}], "client_id": {id:?}, "version": {v:?}, "topics": [{}]{more}}}"#,
        b.addr,
        topics.join(", ")
    )
}

/// fit's `TestMQTTAcrossKills`: QoS 1 messages published while the pipeline runs, killed part
/// way, and while it is away, all reach the sink once it runs again; its session kept them.
#[test]
fn mqtt_across_kills() {
    each("mqtt_across_kills", |b, v| {
        let ctx = guard(Duration::from_secs(5 * 60));
        let seed = seed();
        eprintln!("seed {seed}");
        let mut rnd = Rand::new(seed);
        let name = name("kills", b, v);
        let mem = akit_sync::testconn::memory_store(&name);
        mem.reset();
        let dir = TempDir::new(&name);
        let cfg = source_pipeline(
            dir.path(),
            &name,
            &params(b, &name, v, &[format!("{name}/#")], ""),
            "",
        );
        let mut p = dial(wcfg(&b.addr, v, &format!("{name}-pub")), &ctx);

        // The first run makes the session, and is killed while it reads.
        let points = [
            Point::Emitted,
            Point::Dispatched,
            Point::Written,
            Point::Acknowledged,
        ];
        let at = points[rnd.below(points.len() as u64) as usize];
        // A batch's point is passed once a batch, and how many batches the run makes of the
        // messages depends on how fast they come: a low count, and a run that read every message
        // without reaching it stopped instead (below). fit's test picks the same way, and fails
        // when the point is not reached.
        let mut nth = 1 + rnd.below(3) as i32;
        if at == Point::Emitted {
            nth = 20 + rnd.below(100) as i32; // a record's; the others a batch's
        }
        let seen = Arc::new(AtomicI32::new(0));
        // Once warm: the kill falls among the test's messages.
        let armed = Arc::new(AtomicBool::new(false));
        let (s2, a2) = (Arc::clone(&seen), Arc::clone(&armed));
        let rt = start(
            &cfg,
            Some(Arc::new(move |_, pt| {
                a2.load(Ordering::Acquire)
                    && pt == at
                    && s2.fetch_add(1, Ordering::AcqRel) + 1 == nth
            })),
        );
        warm(&mut p, &ctx, &name, &name);
        armed.store(true, Ordering::Release);
        const N: usize = 400;
        publish(&mut p, &ctx, &name, 1, 0, N / 2);
        // Killed at the point, or, the point not reached, every message of the first half
        // written and acknowledged: the run is stopped, and the second half is published while
        // it is away all the same.
        let all_read = || {
            let got = payloads(&name);
            (0..N / 2).all(|i| got.contains_key(&i.to_string()))
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        let mut ended = false;
        while !ended && std::time::Instant::now() < deadline {
            // Asked again at each event of the runtime, and every 100 ms.
            ended = rt.wait(Duration::from_millis(100), |st| {
                st.iter().any(|s| s.state == "killed")
                    || all_read()
                        && st
                            .iter()
                            .all(|s| s.queue.read > 0 && s.queue.acknowledged >= s.queue.read)
            });
        }
        assert!(
            ended,
            "neither killed at {at:?} {nth} nor done: {:?}",
            rt.status()
        );
        let killed = rt.status().iter().any(|s| s.state == "killed");
        if !killed {
            eprintln!(
                "{at:?} {nth} not reached ({} seen): the run read every message, stopped instead",
                seen.load(Ordering::Acquire)
            );
        }
        close(rt);
        let before = mem.len();
        // Published while the pipeline is away.
        publish(&mut p, &ctx, &name, 1, N / 2, N / 2);
        let rt = start(&cfg, None);
        let mut got = wait_payloads(&name, N);
        eprintln!(
            "{} at {at:?} after {before} records: {N} messages, {} records",
            if killed { "killed" } else { "stopped" },
            mem.len()
        );
        got.remove("warm");
        assert_eq!(got.len(), N);
        close(rt);
        p.close();
        mem.reset();
        assert!(!ctx.is_done(), "the hang guard");
    });
}

/// fit's `TestMQTTQoS2Once`: QoS 2 messages published while the pipeline runs and while it is
/// stopped reach the sink once each.
#[test]
fn mqtt_qos2_once() {
    each("mqtt_qos2_once", |b, v| {
        let ctx = guard(Duration::from_secs(5 * 60));
        let name = name("qos2", b, v);
        let mem = akit_sync::testconn::memory_store(&name);
        mem.reset();
        let dir = TempDir::new(&name);
        let cfg = source_pipeline(
            dir.path(),
            &name,
            &params(b, &name, v, &[format!("{name}/#")], r#", "qos": 2"#),
            "",
        );
        let mut p = dial(wcfg(&b.addr, v, &format!("{name}-pub")), &ctx);
        const N: usize = 300;
        let rt = start(&cfg, None);
        warm(&mut p, &ctx, &name, &name);
        publish(&mut p, &ctx, &name, 2, 0, N / 3);
        wait_payloads(&name, N / 3);
        publish(&mut p, &ctx, &name, 2, N / 3, N / 3);
        close(rt);
        publish(&mut p, &ctx, &name, 2, 2 * N / 3, N - 2 * N / 3);
        let rt = start(&cfg, None);
        wait_payloads(&name, N);
        std::thread::sleep(Duration::from_millis(500)); // for copies that would follow
        let mut got = payloads(&name);
        got.remove("warm");
        for (pl, k) in &got {
            assert_eq!(*k, 1, "payload {pl} {k} times");
        }
        assert_eq!(got.len(), N);
        close(rt);
        p.close();
        mem.reset();
    });
}

/// fit's `TestMQTTSinkAndJob`: records published through the sink `mqtt`, a subscriber reading
/// them back, and read again by the source in a job, which ends once idle.
#[test]
fn mqtt_sink_and_job() {
    each("mqtt_sink_and_job", |b, v| {
        let ctx = guard(Duration::from_secs(5 * 60));
        let name = name("sinkjob", b, v);
        let mem = akit_sync::testconn::memory_store(&name);
        mem.reset();
        let mut sub = dial(wcfg(&b.addr, v, &format!("{name}-sub")), &ctx);
        sub.subscribe(
            &ctx,
            &[akit_sync_mqtt::wire::Subscription {
                filter: format!("{name}/#"),
                qos: 2,
                ..Default::default()
            }],
        )
        .unwrap();
        let opts = || Options {
            registry: registry(),
            ..Options::default()
        };
        // The job's session, made by a first job that reads nothing. Each job of a state
        // directory of its own: a job finished is not run again.
        let job = |dir: &TempDir| {
            source_pipeline(
                dir.path(),
                &name,
                &params(
                    b,
                    &format!("{name}-job"),
                    v,
                    &[format!("{name}/#")],
                    r#", "idle": "1s""#,
                ),
                r#""mode": "once","#,
            )
        };
        let d1 = TempDir::new(&format!("{name}-1"));
        let st = run_pipeline(&job(&d1), "p", opts(), &ctx).unwrap();
        assert_eq!(st.state, "finished", "{st:?}");
        const N: usize = 200;
        let mut sink = format!(
            r#"{{"servers": [{:?}], "version": {v:?}, "topic": "{name}/{{namespace}}", "qos": 2"#,
            b.addr
        );
        if v == "5" {
            sink.push_str(r#", "user_properties": {"from": "akit"}, "message_expiry": "1h""#);
        }
        sink.push('}');
        let d2 = TempDir::new(&format!("{name}-2"));
        let cfg = sync_config(
            d2.path(),
            &format!(
                r#"{{"name": "p", "mode": "once",
                "source": {{"module": "generate", "params": {{"records": {N}, "namespace": "gen"}}}},
                "sinks": [{{"name": "m", "batch": {{"max_records": 30, "max_wait": "1ms"}},
                  "sink": {{"module": "mqtt", "params": {sink}}}}}]}}"#
            ),
        );
        let st = run_pipeline(&cfg, "p", opts(), &ctx).unwrap();
        assert_eq!(st.state, "finished", "{st:?}");
        for i in 0..N {
            let m = crate::next(&mut sub, &ctx, Duration::from_secs(30))
                .unwrap_or_else(|| panic!("{i} of {N} messages"));
            assert!(
                m.topic == format!("{name}/gen")
                    && !m.payload.is_empty()
                    && (v != "5"
                        || m.user_properties.len() == 1 && m.user_properties[0].value == "akit"),
                "{i}: {m:?}"
            );
        }
        let d3 = TempDir::new(&format!("{name}-3"));
        let st = run_pipeline(&job(&d3), "p", opts(), &ctx).unwrap();
        assert_eq!(st.state, "finished", "{st:?}");
        let recs = mem.records();
        assert!(
            recs.len() == N && recs[0].namespace == format!("{name}/gen"),
            "the job read {} records",
            recs.len()
        );
        sub.close();
        mem.reset();
    });
}

/// fit's `TestMQTTUnsubscribe`: a topic filter dropped from the config between runs is
/// unsubscribed from: its messages queued while the pipeline was away, and those published
/// after, are not written, and a third run, whose checkpoint names it no more, gets none of
/// them either, as the session no longer holds it.
#[test]
fn mqtt_unsubscribe() {
    each("mqtt_unsubscribe", |b, v| {
        let ctx = guard(Duration::from_secs(5 * 60));
        let name = name("unsub", b, v);
        let mem = akit_sync::testconn::memory_store(&name);
        mem.reset();
        let dir = TempDir::new(&name);
        let mut p = dial(wcfg(&b.addr, v, &format!("{name}-pub")), &ctx);
        let run = |topics: &[&str]| {
            let ts: Vec<String> = topics.iter().map(|t| format!("{name}/{t}")).collect();
            start(
                &source_pipeline(dir.path(), &name, &params(b, &name, v, &ts, ""), ""),
                None,
            )
        };
        let mut sendp = |topic: &str, payload: &str| {
            send(&mut p, &ctx, &format!("{name}/{topic}"), payload);
        };
        let rt = run(&["a/#", "b/#"]);
        {
            let mut p2 = dial(wcfg(&b.addr, v, &format!("{name}-warm")), &ctx);
            warm(&mut p2, &ctx, &format!("{name}/a"), &name);
        }
        sendp("b/1", "b-first");
        wait_payload(&name, "b-first");
        close(rt);
        sendp("b/1", "b-away");
        sendp("a/1", "a-away");

        let rt = run(&["a/#"]);
        wait_payload(&name, "a-away");
        sendp("b/2", "b-after");
        sendp("a/2", "a-after");
        wait_payload(&name, "a-after");
        close(rt);

        let rt = run(&["a/#"]);
        sendp("b/3", "b-third");
        sendp("a/3", "a-third");
        wait_payload(&name, "a-third");
        close(rt);

        // A filter added in a run that gets no message, then dropped: the position-only records
        // of the two runs save each filter set, so the last run's session no longer holds it.
        for topics in [&["a/#", "c/#"][..], &["a/#"]] {
            let rt = run(topics);
            std::thread::sleep(Duration::from_secs(1));
            close(rt);
        }
        let rt = run(&["a/#"]);
        sendp("c/1", "c-last");
        sendp("a/4", "a-last");
        wait_payload(&name, "a-last");
        close(rt);

        // A message queued for a filter since dropped, under a topic a filter added in its place
        // matches: in version 5 it carries the dropped filter's subscription identifier alone,
        // and is not written; in 3.1.1, told by its topic, it is.
        let rt = run(&["a/#", "d/#"]);
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while !payloads(&name).contains_key("d-first") {
            assert!(std::time::Instant::now() < deadline, "d/# never subscribed");
            sendp("d/0", "d-first");
            std::thread::sleep(Duration::from_millis(50));
        }
        close(rt);
        sendp("d/1", "d-away");
        let rt = run(&["a/#", "+/1"]);
        sendp("a/5", "a-fifth");
        wait_payload(&name, "a-fifth");
        std::thread::sleep(Duration::from_millis(500));
        let got = payloads(&name);
        for (pl, want) in [
            ("b-away", 0),
            ("b-after", 0),
            ("b-third", 0),
            ("c-last", 0),
            ("d-away", usize::from(v == "3.1.1")),
        ] {
            assert_eq!(
                got.get(pl).copied().unwrap_or(0),
                want,
                "{pl} written so many times"
            );
        }
        close(rt);
        mem.reset();
    });
}

/// fit's `TestMQTTRewrite`: EMQX's rewrite rule (`tests/mqtt.sh`) moves the filters subscribed
/// and the topics published under akit-rewrite/ to akit-rewritten/, so the source's messages
/// come under topics its filter does not match, and match a filter dropped from `topics`: in
/// version 5, their subscription identifiers say they are the filter's of `topics`, and they
/// are written, both those queued before the UNSUBACK and those after.
#[test]
fn mqtt_rewrite() {
    let _serial = serial();
    let Some(addr) = env("mqtt_rewrite", "AKIT_SYNC_MQTT_EMQX") else {
        return;
    };
    let ctx = guard(Duration::from_secs(3 * 60));
    let b = Broker {
        name: "emqx",
        addr: addr.clone(),
    };
    let name = name("rewrite", &b, "5");
    let (from, to) = (
        format!("akit-rewrite/{name}"),
        format!("akit-rewritten/{name}"),
    );
    let mut p = dial(wcfg(&addr, "5", &format!("{name}-pub")), &ctx);
    let mut sub = dial(wcfg(&addr, "5", &format!("{name}-sub")), &ctx);
    sub.subscribe(
        &ctx,
        &[akit_sync_mqtt::wire::Subscription {
            filter: format!("{from}/#"),
            qos: 1,
            id: 42,
            ..Default::default()
        }],
    )
    .unwrap();
    send(&mut p, &ctx, &format!("{from}/x"), "");
    let m = crate::next(&mut sub, &ctx, Duration::from_secs(30)).expect("no message");
    assert!(
        m.topic == format!("{to}/x") && m.subscription_ids == [42],
        "{} {:?}: not rewritten",
        m.topic,
        m.subscription_ids
    );

    let mem = akit_sync::testconn::memory_store(&name);
    mem.reset();
    let dir = TempDir::new(&name);
    let run = |topics: &[String]| {
        start(
            &source_pipeline(dir.path(), &name, &params(&b, &name, "5", topics, ""), ""),
            None,
        )
    };
    let rt = run(&[format!("{from}/#"), format!("{to}/+")]);
    warm(&mut p, &ctx, &from, &name);
    close(rt);
    send(&mut p, &ctx, &format!("{from}/1"), "away");
    let rt = run(&[format!("{from}/#")]);
    send(&mut p, &ctx, &format!("{from}/2"), "after");
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        let got = payloads(&name);
        if got.get("away") == Some(&1) && got.get("after") == Some(&1) {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "written: {got:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
    close(rt);
    mem.reset();
}
