//! fit's `sync/mongo/wire` tests of the network, ported (I188): `client_test.go`'s run and
//! authentication, SCRAM's server errors, discovery and failover, unreachable servers, timeouts
//! and bad answers, deadlines while finding the primary, cursors and TLS; `edge_test.go`'s
//! connection and pool edges. They run against [`Fake`](super::fake::Fake), fit's in-process
//! fake server, on an engine of their own.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use akit_sync::Ctx;
use akit_sync_net::Net;

use super::fake::{Answer, Fake, doc, fail, msg_of, test_cert};
use super::*;

/// A handler's answer to some commands, the handler before it answering the rest.
type Wrap = Arc<dyn Fn(&str) -> Option<Answer> + Send + Sync>;

fn net() -> Net {
    Net::own().unwrap()
}

fn client(net: &Net, o: Options) -> Client {
    Client::new(net.clone(), o).unwrap()
}

fn opts(hosts: &[&str]) -> Options {
    Options {
        hosts: hosts.iter().map(|h| (*h).to_owned()).collect(),
        ..Options::default()
    }
}

fn ping() -> D {
    doc! {"ping" => 1i32}
}

fn within(d: Duration) -> Option<Instant> {
    Some(Instant::now() + d)
}

/// A string field of a reply.
fn field(reply: &[u8], k: &str) -> String {
    Raw(reply)
        .lookup(k)
        .and_then(|v| v.string_value())
        .map(std::borrow::Cow::into_owned)
        .unwrap_or_default()
}

fn count(f: &Fake, name: &str) -> usize {
    f.commands().iter().filter(|c| *c == name).count()
}

/// A context cancelled from another thread after `d`.
fn cancelled_after(d: Duration) -> Ctx {
    let ctx = Ctx::new();
    let c = ctx.clone();
    std::thread::spawn(move || {
        std::thread::sleep(d);
        c.cancel();
    });
    ctx
}

/// A directory of the test's own, removed when it goes.
struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let d = std::env::temp_dir().join(format!(
            "akit-sync-mongo-{name}-{}-{:?}",
            std::process::id(),
            Instant::now()
        ));
        std::fs::create_dir_all(&d).unwrap();
        TempDir(d)
    }

    fn file(&self, name: &str, data: &str) -> String {
        let p = self.0.join(name);
        std::fs::write(&p, data).unwrap();
        p.display().to_string()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn run_and_auth() {
    let (net, ctx) = (net(), Ctx::new());
    let f = Fake::new();
    f.set(|s| {
        s.user = "fit,=user".to_owned();
        s.pass = "pencil".to_owned();
        s.handle = Arc::new(|name, cmd| {
            if name != "ping" {
                return doc(
                    doc! {"ok" => 0.0, "code" => 59i32, "codeName" => "CommandNotFound",
                    "errmsg" => "no such command", "errorLabels" => vec![Bson::from("Lbl")]},
                );
            }
            let db = cmd.lookup("$db").unwrap().string_value().unwrap();
            doc(doc! {"db" => db.into_owned()})
        });
    });
    let mut o = opts(&[&f.addr]);
    o.username = "fit,=user".to_owned();
    o.password = "pencil".to_owned();
    o.app_name = "a".repeat(200);
    let c = client(&net, o);
    for _ in 0..3 {
        let r = c.run(&ctx, None, "shop", &ping(), &[]).unwrap();
        assert_eq!(field(&r, "db"), "shop");
    }
    // One connection, authenticated once.
    assert_eq!(count(&f, "saslStart"), 1, "{:?}", f.commands());
    match c.run(&ctx, None, "shop", &doc! {"nope" => 1i32}, &[]) {
        Err(Error::Command(ce)) => {
            assert_eq!(ce.code, 59);
            assert!(ce.has_label("Lbl") && !ce.has_label("x"));
            assert!(ce.to_string().contains("CommandNotFound"), "{ce}");
        }
        r => panic!("{r:?}"),
    }
    let o = c.options();
    assert_eq!((o.auth_source.as_str(), o.max_conns), ("admin", 4));
    c.ping(&ctx, None).unwrap();

    // A wrong password, or an unknown user, fails at once.
    for (user, pass) in [("fit,=user", "wrong"), ("other", "pencil")] {
        let mut o = opts(&[&f.addr]);
        o.username = user.to_owned();
        o.password = pass.to_owned();
        match client(&net, o).run(&ctx, None, "x", &ping(), &[]) {
            Err(Error::Command(ce)) if ce.code == 18 => {}
            r => panic!("{user}/{pass}: {r:?}"),
        }
    }

    // A connection alone.
    let mut o = opts(&[]);
    o.username = "fit,=user".to_owned();
    o.password = "pencil".to_owned();
    let mut cn = Conn::dial(&net, &ctx, None, &f.addr, &o).unwrap();
    assert_eq!(cn.addr(), f.addr);
    assert!(cn.hello().is_writable_primary && cn.err().is_none());
    cn.close();
    let e = cn.run(&ctx, None, "x", &ping(), &[]).unwrap_err();
    assert!(is_net_error(&e) && e.to_string().contains("closed"), "{e}");
    o.password = "bad".to_owned();
    assert!(Conn::dial(&net, &ctx, None, &f.addr, &o).is_err());
    c.close();
    assert!(matches!(
        c.run(&ctx, None, "x", &ping(), &[]),
        Err(Error::Closed)
    ));
}

#[test]
fn scram_server_errors() {
    let (net, ctx) = (net(), Ctx::new());
    for mode in [
        "badfirst",
        "badsig",
        "neverdone",
        "continuefail",
        "lastfail",
        "sha1",
    ] {
        let f = Fake::new();
        f.set(|s| {
            s.user = "u".to_owned();
            s.pass = "p".to_owned();
            s.scram_mode = mode.to_owned();
            if mode == "sha1" {
                s.hello = Arc::new(|| {
                    doc(doc! {"isWritablePrimary" => true,
                    "saslSupportedMechs" => vec![Bson::from("SCRAM-SHA-1")]})
                });
            }
        });
        let mut o = opts(&[]);
        o.username = "u".to_owned();
        o.password = "p".to_owned();
        let e = Conn::dial(&net, &ctx, None, &f.addr, &o).unwrap_err();
        if mode == "sha1" {
            assert!(e.to_string().contains("not SCRAM-SHA-256"), "{e}");
            assert_eq!(count(&f, "saslStart"), 0);
        }
    }
}

#[test]
fn discovery_and_failover() {
    let (net, ctx) = (net(), Ctx::new());
    let (a, b) = (Fake::new(), Fake::new());
    let (aa, ba) = (a.addr.clone(), b.addr.clone());
    let primary = Arc::new(Mutex::new(ba.clone()));
    let hello_of = |me: String| -> fake::HelloFn {
        let (p, aa, ba) = (Arc::clone(&primary), aa.clone(), ba.clone());
        Arc::new(move || {
            let p = p.lock().unwrap().clone();
            doc(
                doc! {"isWritablePrimary" => p == me, "secondary" => p != me, "setName" => "rs",
                "primary" => p.as_str(), "me" => me.as_str(),
                "hosts" => vec![Bson::from(aa.as_str()), Bson::from(ba.as_str())],
                "passives" => Vec::<Bson>::new()},
            )
        })
    };
    let answer = |me: String| -> fake::HandleFn {
        let p = Arc::clone(&primary);
        Arc::new(move |_, _| {
            if *p.lock().unwrap() != me {
                return doc(doc! {"ok" => 0.0, "code" => 10107i32,
                "codeName" => "NotWritablePrimary", "errmsg" => "not primary"});
            }
            doc(doc! {"me" => me.as_str()})
        })
    };
    a.set(|s| (s.hello, s.handle) = (hello_of(aa.clone()), answer(aa.clone())));
    b.set(|s| (s.hello, s.handle) = (hello_of(ba.clone()), answer(ba.clone())));

    // Only a is a seed: it names b the primary.
    let mut o = opts(&[&aa]);
    o.replica_set = "rs".to_owned();
    let c = client(&net, o);
    assert_eq!(c.primary(&ctx, None).unwrap(), ba);
    let r = c.run(&ctx, None, "admin", &ping(), &[]).unwrap();
    assert_eq!(field(&r, "me"), ba);
    // b steps down: the command it refuses is sent again to a.
    *primary.lock().unwrap() = aa.clone();
    let r = c.run(&ctx, None, "admin", &ping(), &[]).unwrap();
    assert_eq!(field(&r, "me"), aa);
    assert_eq!(c.primary(&ctx, None).unwrap(), aa);
    // a's connections are cut: the next command finds a again.
    a.close();
    let a2 = Fake::at(&aa);
    a2.set(|s| (s.hello, s.handle) = (hello_of(aa.clone()), answer(aa.clone())));
    let r = c.run(&ctx, None, "admin", &ping(), &[]).unwrap();
    assert_eq!(field(&r, "me"), aa);
    // While no member is primary, finding one waits, then gives up.
    *primary.lock().unwrap() = "127.0.0.1:1".to_owned();
    let mut o = opts(&[&aa, &ba]);
    o.replica_set = "rs".to_owned();
    o.server_selection_timeout = Duration::from_millis(300);
    let e = client(&net, o)
        .run(&ctx, None, "admin", &ping(), &[])
        .unwrap_err();
    assert!(e.to_string().contains("no primary found"), "{e}");
    // A server of another set is not taken.
    *primary.lock().unwrap() = ba.clone();
    let mut o = opts(&[&ba]);
    o.replica_set = "other".to_owned();
    o.server_selection_timeout = Duration::from_millis(200);
    let c3 = client(&net, o);
    let e = c3.primary(&ctx, None).unwrap_err();
    assert!(e.to_string().contains(r#"of replica set "rs""#), "{e}");
    // The context's end ends the search.
    let done = Ctx::new();
    done.cancel();
    assert!(c3.primary(&done, None).unwrap_err().is_stopped());
}

#[test]
fn not_primary_is_retried_once_and_get_more_never() {
    let (net, ctx) = (net(), Ctx::new());
    let f = Fake::new();
    f.set(|s| {
        s.handle = Arc::new(|name, _| match name {
            "find" => doc(doc! {"cursor" => doc! {"id" => 5i64, "ns" => "d.c",
            "firstBatch" => Vec::<Bson>::new()}}),
            _ => fail(10107, "not primary"),
        });
    });
    let c = client(&net, opts(&[&f.addr]));
    let e = c.run(&ctx, None, "d", &ping(), &[]).unwrap_err();
    assert!(is_not_primary(&e), "{e}");
    assert_eq!(count(&f, "ping"), 2, "sent twice at most");
    let mut cur = c
        .cursor(
            &ctx,
            None,
            "d",
            &doc! {"find" => "c"},
            CursorOptions::default(),
        )
        .unwrap();
    assert!(is_not_primary(&cur.next_batch(&ctx, None).unwrap_err()));
    assert_eq!(count(&f, "getMore"), 1, "a getMore is never sent again");
    assert_eq!(cur.id(), 0);
    // A connection's error is retried too: the first find's connection is cut.
    let cut = Arc::new(AtomicBool::new(false));
    let k = Arc::clone(&cut);
    f.set(|s| {
        s.handle = Arc::new(move |_, _| {
            if k.swap(true, Ordering::AcqRel) {
                doc(D::new())
            } else {
                Answer::Close
            }
        });
    });
    c.run(&ctx, None, "d", &ping(), &[]).unwrap();
    assert!(cut.load(Ordering::Acquire));
}

#[test]
fn unreachable() {
    let (net, ctx) = (net(), Ctx::new());
    let addr = {
        let ln = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        ln.local_addr().unwrap().to_string()
    };
    let mut o = opts(&[&addr]);
    o.server_selection_timeout = Duration::from_millis(200);
    let e = client(&net, o)
        .run(&ctx, None, "x", &ping(), &[])
        .unwrap_err();
    assert!(e.to_string().contains(&addr), "{e}");
    assert!(Client::new(net.clone(), Options::default()).is_err());
    let e = Conn::dial(&net, &ctx, None, &addr, &Options::default()).unwrap_err();
    assert!(is_net_error(&e), "{e}");
    // An old server is refused.
    let f = Fake::new();
    f.set(|s| {
        s.hello = Arc::new(|| doc(doc! {"isWritablePrimary" => true, "maxWireVersion" => 6i32}));
    });
    let e = Conn::dial(&net, &ctx, None, &f.addr, &Options::default()).unwrap_err();
    assert!(e.to_string().contains("wire version 6"), "{e}");
    // A cached primary that is gone, then answers that it is a secondary, is not taken.
    let g = Fake::new();
    let mut o = opts(&[&g.addr]);
    o.server_selection_timeout = Duration::from_millis(300);
    let c2 = client(&net, o);
    c2.primary(&ctx, None).unwrap();
    c2.drop_idle();
    g.set(|s| s.hello = Arc::new(|| doc(doc! {"isWritablePrimary" => false})));
    assert!(c2.primary(&ctx, None).is_err(), "a secondary taken");
    g.set(|s| {
        s.hello = Arc::new(|| doc(doc! {"isWritablePrimary" => true}));
        s.user = "u".to_owned();
        s.pass = "p".to_owned();
    });
    let mut o = opts(&[&g.addr]);
    o.username = "u".to_owned();
    o.password = "p".to_owned();
    let c3 = client(&net, o);
    c3.primary(&ctx, None).unwrap();
    c3.drop_idle();
    g.set(|s| s.pass = "q".to_owned());
    assert!(
        c3.primary(&ctx, None).is_err(),
        "a wrong password, the primary cached"
    );
    c3.lost(c3.generation());
    assert!(
        c3.primary(&ctx, None).is_err(),
        "a wrong password, the primary found"
    );
}

#[test]
fn timeouts_and_bad_answers() {
    let (net, ctx) = (net(), Ctx::new());
    let f = Fake::new();
    let mode = Arc::new(Mutex::new(""));
    let m = Arc::clone(&mode);
    f.set(|s| {
        s.handle = Arc::new(move |_, _| {
            let ok = || msg_of(&doc! {"ok" => 1i32});
            match *m.lock().unwrap() {
                "hang" => Answer::Nothing,
                "close" => Answer::Close,
                "huge" => {
                    let mut b = (100u32 << 20).to_le_bytes().to_vec();
                    b.extend_from_slice(&[0; 12]);
                    Answer::Reply(b)
                }
                "wrongid" => {
                    let mut b = ok();
                    b[8..12].copy_from_slice(&999_999i32.to_le_bytes());
                    Answer::Bytes(b)
                }
                "opcode" => {
                    let mut b = ok();
                    b[12..16].copy_from_slice(&1u32.to_le_bytes());
                    Answer::Reply(b)
                }
                "malformed" => {
                    let mut b = ok();
                    b[HEADER_SIZE + 4] = 9;
                    Answer::Reply(b)
                }
                "moretocome" => {
                    let mut b = ok();
                    b[HEADER_SIZE] = 2;
                    Answer::Reply(b)
                }
                _ => doc(D::new()),
            }
        });
    });
    let set = |m: &'static str| *mode.lock().unwrap() = m;
    let mut o = opts(&[&f.addr]);
    o.timeout = Duration::from_millis(150);
    let c = client(&net, o);
    c.run(&ctx, None, "x", &ping(), &[]).unwrap();
    // No answer: the timeout ends the wait and closes the connection, and the next works.
    set("hang");
    let e = c.run(&ctx, None, "x", &ping(), &[]).unwrap_err();
    assert!(is_net_error(&e), "hang: {e}");
    set("");
    c.run(&ctx, None, "x", &ping(), &[]).unwrap();
    // The caller's deadline, with a timeout far off.
    let mut o = opts(&[&f.addr]);
    o.timeout = Duration::from_secs(3600);
    let c = client(&net, o);
    c.run(&ctx, None, "x", &ping(), &[]).unwrap();
    set("hang");
    let e = c
        .run(&ctx, within(Duration::from_millis(100)), "x", &ping(), &[])
        .unwrap_err();
    assert!(e.is_deadline(), "deadline: {e}");
    set("");
    c.run(&ctx, None, "x", &ping(), &[]).unwrap();
    // The context's end, before and during a round trip.
    let done = Ctx::new();
    done.cancel();
    let e = c.run(&done, None, "x", &ping(), &[]).unwrap_err();
    assert!(e.is_stopped(), "cancelled: {e}");
    set("hang");
    let t = Instant::now();
    let e = c
        .run(
            &cancelled_after(Duration::from_millis(100)),
            None,
            "x",
            &ping(),
            &[],
        )
        .unwrap_err();
    assert!(
        e.is_stopped() && t.elapsed() < Duration::from_secs(30),
        "{e}"
    );
    for m in [
        "close",
        "huge",
        "wrongid",
        "opcode",
        "malformed",
        "moretocome",
    ] {
        set(m);
        let t = Instant::now();
        let e = c.run(&ctx, None, "x", &ping(), &[]).unwrap_err();
        assert!(is_net_error(&e), "{m}: {e}");
        // Refused at once, not waited for.
        assert!(t.elapsed() < Duration::from_secs(30), "{m}: waited");
        if m == "huge" {
            assert!(e.to_string().contains("the most is 48000000"), "{e}");
        }
    }
    set("");
    // A command larger than a message may be is not sent.
    let mut o = opts(&[&f.addr]);
    o.max_message_bytes = 1000;
    let c = client(&net, o);
    let e = c
        .run(
            &ctx,
            None,
            "x",
            &doc! {"ping" => 1i32, "pad" => "x".repeat(2000)},
            &[],
        )
        .unwrap_err();
    assert!(!is_net_error(&e) && e.to_string().contains("larger"), "{e}");
    let e = c
        .run(&ctx, None, "x", &doc! {"pi\0ng" => 1i32}, &[])
        .unwrap_err();
    assert!(!is_net_error(&e), "an unwritable command sent: {e}");
    c.run(&ctx, None, "x", &ping(), &[]).unwrap();
}

#[test]
fn an_answer_past_the_servers_bound_is_refused_before_it_is_read() {
    let (net, ctx) = (net(), Ctx::new());
    let f = Fake::new();
    f.set(|s| {
        s.hello = Arc::new(|| {
            doc(doc! {"isWritablePrimary" => true, "maxMessageSizeBytes" => 1i32 << 20})
        });
        // A header that says 2 MiB, and nothing after it.
        s.handle = Arc::new(|_, _| {
            let mut b = (2u32 << 20).to_le_bytes().to_vec();
            b.extend_from_slice(&[0; 12]);
            b[12..16].copy_from_slice(&OP_MSG.to_le_bytes());
            Answer::Reply(b)
        });
    });
    let c = client(&net, opts(&[&f.addr]));
    let e = c.run(&ctx, None, "x", &ping(), &[]).unwrap_err();
    assert!(
        is_net_error(&e) && e.to_string().contains("the most is 1048576"),
        "{e}"
    );
}

#[test]
fn deadline_while_finding() {
    let (net, ctx) = (net(), Ctx::new());
    // Accepts, and never answers.
    let f = Fake::new();
    f.set(|s| s.hello = Arc::new(|| Answer::Nothing));
    let c = client(&net, opts(&[&f.addr]));
    let e = c
        .run(&ctx, within(Duration::from_millis(100)), "x", &ping(), &[])
        .unwrap_err();
    assert!(e.is_deadline(), "deadline: {e}");
    // The selection timeout's end is not the caller's.
    let mut o = opts(&[&f.addr]);
    o.connect_timeout = Duration::from_millis(50);
    o.server_selection_timeout = Duration::from_millis(200);
    let e = client(&net, o)
        .run(&ctx, None, "x", &ping(), &[])
        .unwrap_err();
    assert!(
        !e.is_deadline() && e.to_string().contains("no primary found (within"),
        "{e}"
    );
    // The context's end, from another thread, ends the search's wait between rounds.
    let addr = {
        let ln = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        ln.local_addr().unwrap().to_string()
    };
    let c = client(&net, opts(&[&addr]));
    let t = Instant::now();
    let e = c
        .run(
            &cancelled_after(Duration::from_millis(150)),
            None,
            "x",
            &ping(),
            &[],
        )
        .unwrap_err();
    assert!(e.is_stopped(), "{e}");
    assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
}

#[test]
fn cursor() {
    let (net, ctx) = (net(), Ctx::new());
    let f = Fake::new();
    let docs = |from: i64, n: i64| -> Vec<Bson> {
        (from..from + n)
            .map(|i| Bson::from(doc! {"_id" => i}))
            .collect()
    };
    let gm = Arc::new(AtomicI32::new(0));
    let killed = Arc::new(AtomicI32::new(0));
    let (g, k) = (Arc::clone(&gm), Arc::clone(&killed));
    f.set(|s| {
        s.handle = Arc::new(move |name, cmd| match name {
            "find" => {
                g.store(0, Ordering::Release);
                doc(doc! {"cursor" => doc! {"id" => 7i64, "ns" => "db.coll",
                "firstBatch" => docs(0, 2)}})
            }
            "getMore" => {
                let coll = cmd.lookup("collection").unwrap().string_value().unwrap();
                if coll != "coll" {
                    return fail(1, &format!("coll {coll}"));
                }
                match g.fetch_add(1, Ordering::AcqRel) + 1 {
                    1 => doc(doc! {"cursor" => doc! {"id" => 7i64, "ns" => "db.coll",
                    "nextBatch" => Vec::<Bson>::new(),
                    "postBatchResumeToken" => doc! {"_data" => "x"}}}),
                    2 => doc(doc! {"cursor" => doc! {"id" => 7i64, "ns" => "db.coll",
                    "nextBatch" => docs(2, 2)}}),
                    _ => doc(doc! {"cursor" => doc! {"id" => 0i64, "ns" => "db.coll",
                    "nextBatch" => docs(4, 1)}}),
                }
            }
            "killCursors" => {
                k.fetch_add(1, Ordering::AcqRel);
                doc(D::new())
            }
            "bad" => doc(doc! {"cursor" => 1i32}),
            "noid" => doc(doc! {"cursor" => doc! {"firstBatch" => Vec::<Bson>::new()}}),
            "nondoc" => doc(doc! {"cursor" => doc! {"id" => 0i64,
            "firstBatch" => vec![Bson::from(1i32)]}}),
            "fail" => fail(2, "no"),
            "badmore" => doc(doc! {"cursor" => doc! {"id" => 3i64, "ns" => "db.c",
            "firstBatch" => Vec::<Bson>::new()}}),
            _ => doc(D::new()),
        });
    });
    let mut o = opts(&[&f.addr]);
    o.max_conns = 1;
    let c = client(&net, o);
    let find = doc! {"find" => "coll"};
    let co = CursorOptions {
        batch_size: 2,
        max_await: Duration::from_secs(1),
    };
    let mut cur = c.cursor(&ctx, None, "db", &find, co).unwrap();
    assert_eq!(cur.id(), 7);
    assert_eq!(cur.batch_len(), 2);
    assert_eq!(cur.batch().count(), 2);
    assert!(cur.post_batch_resume_token().is_none());
    let mut ids = Vec::new();
    while let Some(d) = cur.next(&ctx, None).unwrap() {
        let n = d.lookup("_id").unwrap().int().unwrap();
        ids.push(n);
        if n == 2 {
            assert!(cur.post_batch_resume_token().is_some(), "no resume token");
        }
    }
    assert_eq!(ids, [0, 1, 2, 3, 4]);
    assert!(!cur.next_batch(&ctx, None).unwrap(), "past the end");
    cur.close(&ctx, None).unwrap();
    // The cursor gave its connection back: with max_conns 1, this runs.
    let mut cur = c
        .cursor(&ctx, None, "db", &find, CursorOptions::default())
        .unwrap();
    cur.close(&ctx, None).unwrap();
    assert_eq!(killed.load(Ordering::Acquire), 1);
    assert!(!cur.next_batch(&ctx, None).unwrap(), "closed cursor read");
    cur.close(&ctx, None).unwrap();
    for name in ["bad", "noid", "nondoc", "fail"] {
        let cmd = doc! {name => "coll"};
        assert!(
            c.cursor(&ctx, None, "db", &cmd, CursorOptions::default())
                .is_err(),
            "{name}: a cursor"
        );
    }
    // A getMore that fails, or whose answer cannot be read, ends it.
    let mut cur = c
        .cursor(
            &ctx,
            None,
            "db",
            &doc! {"badmore" => "c"},
            CursorOptions::default(),
        )
        .unwrap();
    assert!(
        cur.next_batch(&ctx, None).is_err(),
        "getMore of a wrong collection"
    );
    drop(cur);
    let wrap = |f: &Fake, w: Wrap| {
        f.set(|s| {
            let h = Arc::clone(&s.handle);
            s.handle = Arc::new(move |name, cmd| w(name).unwrap_or_else(|| h(name, cmd)));
        });
    };
    wrap(
        &f,
        Arc::new(|name| (name == "getMore").then(|| doc(doc! {"cursor" => "x"}))),
    );
    let mut cur = c
        .cursor(&ctx, None, "db", &find, CursorOptions::default())
        .unwrap();
    assert!(cur.next_batch(&ctx, None).is_err(), "bad getMore answer");
    drop(cur);
    // A cursor command refused by a primary that stepped down is sent again.
    let refused = Arc::new(AtomicBool::new(false));
    let r = Arc::clone(&refused);
    wrap(
        &f,
        Arc::new(move |name| {
            (name == "find" && !r.swap(true, Ordering::AcqRel)).then(|| fail(10107, "not primary"))
        }),
    );
    let mut cur = c
        .cursor(&ctx, None, "db", &find, CursorOptions::default())
        .unwrap();
    assert!(refused.load(Ordering::Acquire));
    cur.close(&ctx, None).unwrap();
    // Waiting for a connection ends with the context, and with the deadline.
    let mut held = c
        .cursor(&ctx, None, "db", &find, CursorOptions::default())
        .unwrap();
    let done = Ctx::new();
    done.cancel();
    let e = c
        .cursor(&done, None, "db", &find, CursorOptions::default())
        .unwrap_err();
    assert!(e.is_stopped(), "waiting: {e}");
    let e = c
        .run(&ctx, within(Duration::from_millis(100)), "db", &ping(), &[])
        .unwrap_err();
    assert!(e.is_deadline(), "waiting: {e}");
    let t = Instant::now();
    let e = c
        .run(
            &cancelled_after(Duration::from_millis(100)),
            None,
            "db",
            &ping(),
            &[],
        )
        .unwrap_err();
    assert!(
        e.is_stopped() && t.elapsed() < Duration::from_secs(10),
        "{e}"
    );
    // Given back, the connection is taken by a waiter.
    let c2 = c.clone();
    let w = std::thread::spawn(move || c2.ping(&Ctx::new(), within(Duration::from_secs(30))));
    std::thread::sleep(Duration::from_millis(50));
    held.close(&ctx, None).unwrap();
    w.join().unwrap().unwrap();
    // A cursor dropped unexhausted closes its connection and gives its place back.
    let cur = c
        .cursor(&ctx, None, "db", &find, CursorOptions::default())
        .unwrap();
    drop(cur);
    c.ping(&ctx, within(Duration::from_secs(30))).unwrap();
}

#[test]
fn tls() {
    let (net, ctx) = (net(), Ctx::new());
    let (cert, key, cfg) = test_cert();
    let f = Fake::tls(cfg);
    let dir = TempDir::new("tls");
    let ca = dir.file("ca.pem", &cert);
    let pair = dir.file("pair.pem", &format!("{cert}{key}"));
    let o = parse_uri(&format!("mongodb://{}/?tlsCAFile={ca}", f.addr)).unwrap();
    let mut cn = Conn::dial(&net, &ctx, None, &f.addr, &o).unwrap();
    assert!(cn.hello().is_writable_primary);
    cn.close();
    let c = client(&net, o);
    c.ping(&ctx, None).unwrap();
    // With a client certificate of one PEM of the certificate and its key.
    let o = parse_uri(&format!(
        "mongodb://{}/?tlsCAFile={ca}&tlsCertificateKeyFile={pair}",
        f.addr
    ))
    .unwrap();
    client(&net, o).ping(&ctx, None).unwrap();
    // Without the CA, the server is not trusted.
    let (other, _, _) = test_cert();
    let other = dir.file("other.pem", &other);
    let o = parse_uri(&format!("mongodb://{}/?tlsCAFile={other}", f.addr)).unwrap();
    let e = Conn::dial(&net, &ctx, None, &f.addr, &o).unwrap_err();
    assert!(is_net_error(&e), "untrusted: {e}");
    // Files that cannot be read are the client's error.
    for bad in [
        format!("tlsCAFile={}", dir.0.join("missing.pem").display()),
        format!("tlsCAFile={}", dir.file("empty.pem", "nothing")),
        format!("tlsCertificateKeyFile={ca}"),
    ] {
        let o = parse_uri(&format!("mongodb://{}/?{bad}", f.addr)).unwrap();
        assert!(Client::new(net.clone(), o).is_err(), "{bad}");
    }
}

#[test]
fn connection_string_options_applied() {
    let (net, ctx) = (net(), Ctx::new());
    let o = parse_uri(
        "mongodb://u:p@h1,h2:27018,h1/db?replicaSet=rs&connectTimeoutMS=1500&socketTimeoutMS=2000\
         &serverSelectionTimeoutMS=3000&maxPoolSize=7&appName=x",
    )
    .unwrap();
    let c = client(&net, o);
    let o = c.options();
    assert_eq!(o.hosts, ["h1:27017", "h2:27018"]);
    assert_eq!(
        (o.replica_set.as_str(), o.auth_source.as_str(), o.max_conns),
        ("rs", "db", 7)
    );
    assert_eq!(o.connect_timeout, Duration::from_millis(1500));
    assert_eq!(o.timeout, Duration::from_secs(2));
    assert_eq!(o.server_selection_timeout, Duration::from_secs(3));
    // maxPoolSize bounds the connections; socketTimeoutMS a round trip.
    let f = Fake::new();
    let hang = Arc::new(AtomicBool::new(false));
    let h = Arc::clone(&hang);
    f.set(|s| {
        s.handle = Arc::new(move |name, _| match name {
            "find" => doc(doc! {"cursor" => doc! {"id" => 1i64, "ns" => "d.c",
            "firstBatch" => Vec::<Bson>::new()}}),
            _ if h.load(Ordering::Acquire) => Answer::Nothing,
            _ => doc(D::new()),
        });
    });
    let o = parse_uri(&format!(
        "mongodb://{}/?maxPoolSize=1&socketTimeoutMS=150",
        f.addr
    ))
    .unwrap();
    let c = client(&net, o);
    let mut cur = c
        .cursor(
            &ctx,
            None,
            "d",
            &doc! {"find" => "c"},
            CursorOptions::default(),
        )
        .unwrap();
    let e = c
        .run(&ctx, within(Duration::from_millis(100)), "d", &ping(), &[])
        .unwrap_err();
    assert!(e.is_deadline(), "{e}");
    cur.close(&ctx, None).unwrap();
    hang.store(true, Ordering::Release);
    let t = Instant::now();
    let e = c.run(&ctx, None, "d", &ping(), &[]).unwrap_err();
    assert!(is_net_error(&e), "{e}");
    assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
}

#[test]
fn conn_edges() {
    let (net, ctx) = (net(), Ctx::new());
    let f = Fake::new();
    f.set(|s| {
        s.hello = Arc::new(|| doc(doc! {"ismaster" => true, "maxMessageSizeBytes" => 4i32 << 20}));
    });
    let mut cn = Conn::dial(&net, &ctx, None, &f.addr, &Options::default()).unwrap();
    assert!(cn.hello().is_writable_primary);
    assert_eq!(cn.max_message_bytes(), 4 << 20);
    let done = Ctx::new();
    done.cancel();
    let e = cn.run(&done, None, "x", &ping(), &[]).unwrap_err();
    assert!(e.is_stopped() && cn.err().is_none(), "cancelled: {e}");
    // A command larger than the server takes; one below it, whose buffers are not kept.
    let big = doc! {"ping" => 1i32, "pad" => "x".repeat(5 << 20)};
    assert!(cn.run(&ctx, None, "x", &big, &[]).is_err());
    let large = doc! {"ping" => 1i32, "pad" => "x".repeat(2 << 20)};
    cn.run(&ctx, None, "x", &large, &[]).unwrap();
    cn.run(&ctx, None, "x", &ping(), &[]).unwrap();
    // A write to a connection the server closed fails.
    f.set(|s| s.handle = Arc::new(|_, _| Answer::Close));
    let _ = cn.run(&ctx, None, "x", &ping(), &[]);
    let e = cn.run(&ctx, None, "x", &ping(), &[]).unwrap_err();
    assert!(is_net_error(&e), "after close: {e}");
    // A hello that fails.
    let g = Fake::new();
    g.set(|s| s.hello = Arc::new(|| fail(1, "no")));
    assert!(Conn::dial(&net, &ctx, None, &g.addr, &Options::default()).is_err());
}

#[test]
fn pool_edges() {
    let (net, ctx) = (net(), Ctx::new());
    let f = Fake::new();
    f.set(|s| {
        s.handle = Arc::new(|_, _| {
            doc(doc! {"cursor" => doc! {"id" => 1i64, "ns" => "d.c",
            "firstBatch" => Vec::<Bson>::new()}})
        });
    });
    let mut o = opts(&[&f.addr]);
    o.max_conns = 2;
    let c = client(&net, o);
    // Two cursors' connections, both given back: those of a lost generation are closed.
    let mut curs: Vec<Cursor> = (0..2)
        .map(|_| {
            c.cursor(
                &ctx,
                None,
                "d",
                &doc! {"find" => "c"},
                CursorOptions::default(),
            )
            .unwrap()
        })
        .collect();
    let generation = c.generation();
    c.lost(generation);
    c.lost(generation); // an old generation: nothing
    assert_eq!(c.generation(), generation + 1);
    for cur in &mut curs {
        cur.close(&ctx, None).unwrap();
    }
    assert_eq!(c.idle_len(), 0, "idle of a lost generation");
    // The primary found again among the hosts; a cached one whose connections are gone.
    c.primary(&ctx, None).unwrap();
    assert_eq!(c.idle_len(), 1);
    c.drop_idle();
    c.primary(&ctx, None).unwrap();
    // A closed client closes what is given back.
    let cn = c.acquire(&ctx, None).unwrap();
    c.close();
    c.release(cn, None);
    assert_eq!(c.idle_len(), 0, "given back to a closed client");
    assert!(matches!(c.primary(&ctx, None), Err(Error::Closed)));
}
