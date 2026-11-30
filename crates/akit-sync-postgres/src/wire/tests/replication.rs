//! fit's `replication_test.go`.

use std::sync::{Mutex, mpsc};
use std::time::Duration;

use akit_sync::Time;

use super::super::{Error, Lsn, ReplicationMessage, SlotOptions, Snapshot, StandbyStatus, System};
use super::wire::time_at;
use super::{Fake, cs, repl_session, session, u16b, u64b};

/// Records each query the fake reads.
fn queries() -> (
    impl Fn(&mut Fake) + Send + Sync + Clone + 'static,
    impl Fn() -> String,
) {
    let (tx, rx) = mpsc::channel::<String>();
    let tx = std::sync::Arc::new(Mutex::new(tx));
    let q = move |f: &mut Fake| {
        let (_, b) = f.read();
        let s = String::from_utf8_lossy(&b)
            .trim_end_matches('\0')
            .to_owned();
        let _ = tx.lock().unwrap().send(s);
    };
    let next = move || rx.recv_timeout(Duration::from_secs(10)).unwrap();
    (q, next)
}

#[test]
fn replication_commands() {
    let (q, next) = queries();
    let (mut c, _srv) = repl_session("16.4", move |f| {
        q(f);
        f.result(&[
            ("systemid", "7300"),
            ("timeline", "1"),
            ("xlogpos", "0/16B3748"),
            ("dbname", "fit"),
        ]);
        q(f);
        f.result(&[
            ("slot_name", "s"),
            ("consistent_point", "0/16B3780"),
            ("snapshot_name", "00000003-00000002-1"),
            ("output_plugin", "pgoutput"),
        ]);
        q(f);
        f.send(b'C', &[&cs("DROP_REPLICATION_SLOT")]);
        f.z();
        q(f); // a bad LSN
        f.result(&[
            ("systemid", "7300"),
            ("timeline", "1"),
            ("xlogpos", "nope"),
            ("dbname", "fit"),
        ]);
        q(f);
        f.result(&[("slot_name", "s"), ("consistent_point", "nope")]);
        q(f); // no result at all
        f.z();
        q(f);
        f.err_resp("42710", "replication slot \"s\" already exists");
        f.z();
        f.until(b'X');
    });
    let sys = c.identify_system().unwrap();
    assert_eq!(
        sys,
        System {
            system_id: "7300".into(),
            timeline: 1,
            xlog_pos: Lsn(0x16B_3748),
            db_name: "fit".into()
        }
    );
    assert_eq!(next(), "IDENTIFY_SYSTEM");
    let o = SlotOptions {
        temporary: true,
        snapshot: Snapshot::Export,
        ..SlotOptions::default()
    };
    let sl = c.create_replication_slot("s", &o).unwrap();
    assert!(!sl.snapshot_name.is_empty());
    assert_eq!(sl.consistent_point, Lsn(0x16B_3780));
    assert_eq!(sl.plugin, "pgoutput");
    assert_eq!(
        next(),
        r#"CREATE_REPLICATION_SLOT "s" TEMPORARY LOGICAL "pgoutput" (SNAPSHOT 'export')"#
    );
    c.drop_replication_slot("s", true).unwrap();
    assert_eq!(next(), r#"DROP_REPLICATION_SLOT "s" WAIT"#);
    assert!(c.identify_system().is_err(), "a bad LSN read");
    next();
    assert!(
        c.create_replication_slot("s", &SlotOptions::default())
            .is_err(),
        "a bad LSN read"
    );
    next();
    assert!(c.identify_system().is_err(), "no result");
    next();
    let e = c
        .create_replication_slot("s", &SlotOptions::default())
        .unwrap_err();
    assert_eq!(e.server().map(|s| s.code.as_str()), Some("42710"), "{e}");
    next();

    // Before 15, the old syntax.
    let (q, next) = queries();
    let (mut c, _srv) = repl_session("13.18", move |f| {
        for _ in 0..3 {
            q(f);
            f.result(&[("slot_name", "s"), ("consistent_point", "0/1")]);
        }
        f.until(b'X');
    });
    for (snap, want) in [
        (Snapshot::Export, "EXPORT_SNAPSHOT"),
        (Snapshot::Use, "USE_SNAPSHOT"),
        (Snapshot::Nothing, "NOEXPORT_SNAPSHOT"),
    ] {
        let o = SlotOptions {
            plugin: "wal2json".into(),
            snapshot: snap,
            ..SlotOptions::default()
        };
        c.create_replication_slot("s", &o).unwrap();
        assert_eq!(
            next(),
            format!(r#"CREATE_REPLICATION_SLOT "s" LOGICAL "wal2json" {want}"#)
        );
    }
    assert!(
        Snapshot::parse("later").is_err(),
        "an unknown snapshot action"
    );
    assert_eq!(Snapshot::parse("").unwrap(), Snapshot::Nothing);

    // Not a replication connection.
    let (mut n, _srv) = session(|f| {
        f.until(b'X');
    });
    assert!(
        n.identify_system().is_err(),
        "IDENTIFY_SYSTEM without replication"
    );
    assert!(
        n.start_replication("s", Lsn(0), &[]).is_err(),
        "START_REPLICATION without replication"
    );
    assert!(
        n.receive_replication().is_err(),
        "a stream without START_REPLICATION"
    );
    assert!(
        n.send_standby_status(StandbyStatus::default()).is_err(),
        "a status without START_REPLICATION"
    );
    n.end_replication().unwrap();
}

#[test]
fn replication_stream() {
    let (stx, srx) = mpsc::channel::<Vec<u8>>();
    let stx = Mutex::new(stx);
    let (q, next) = queries();
    let now: Time = time_at((2026, 1, 2), (3, 4, 5), 6000, 0);
    let us = ((now.secs - 946_684_800) * 1_000_000 + i64::from(now.nanos / 1000)) as u64;
    let (mut c, _srv) = repl_session("17.2", move |f| {
        q(f);
        f.send(b'W', &[&[0], &u16b(0)]);
        f.send(
            b'd',
            &[b"w", &u64b(0x100), &u64b(0x200), &u64b(us), b"Bbegin"],
        );
        f.send(b'd', &[b"k", &u64b(0x200), &u64b(us), &[1]]);
        f.send(b'd', &[b"?"]); // skipped
        f.send(b'd', &[b"k", &u64b(0x300), &u64b(us), &[0]]);
        for _ in 0..2 {
            let (typ, b) = f.read();
            if typ == b'd' {
                let _ = stx.lock().unwrap().send(b);
            }
        }
        f.send(b'c', &[]); // the server ends the stream
        f.until(b'c');
        f.send(b'C', &[&cs("START_REPLICATION")]);
        f.z();
        // Again, ended by the client, with an error in the reply.
        f.read();
        f.send(b'W', &[&[0], &u16b(0)]);
        f.until(b'c');
        f.send(b'c', &[]);
        f.err_resp("XX000", "late");
        f.z();
        // Refused.
        f.read();
        f.err_resp("42704", "replication slot \"x\" does not exist");
        f.z();
        // A stream that the server breaks with an error.
        f.read();
        f.send(b'W', &[&[0], &u16b(0)]);
        f.err_resp("57P01", "terminating connection");
        f.z();
        f.until(b'X');
    });
    c.start_replication(
        "s",
        Lsn(0x16B_3780),
        &[("proto_version", "2"), ("publication_names", "p'1")],
    )
    .unwrap();
    assert_eq!(
        next(),
        r#"START_REPLICATION SLOT "s" LOGICAL 0/16B3780 ("proto_version" '2', "publication_names" 'p''1')"#
    );
    match c.receive_replication().unwrap() {
        ReplicationMessage::XLogData(x) => {
            assert_eq!(x.wal_start, Lsn(0x100));
            assert_eq!(x.server_end, Lsn(0x200));
            assert_eq!(x.server_time, now);
            assert_eq!(x.data, b"Bbegin");
        }
        m => panic!("{m:?}"),
    }
    match c.receive_replication().unwrap() {
        ReplicationMessage::Keepalive(k) => {
            assert!(k.reply_requested);
            assert_eq!(k.server_end, Lsn(0x200));
        }
        m => panic!("{m:?}"),
    }
    c.send_standby_status(StandbyStatus {
        write: Lsn(0x200),
        flush: Lsn(0x180),
        apply: Lsn(0x100),
        reply_requested: true,
    })
    .unwrap();
    match c.receive_replication().unwrap() {
        ReplicationMessage::Keepalive(k) => {
            assert!(!k.reply_requested);
            assert_eq!(k.server_end, Lsn(0x300));
        }
        m => panic!("{m:?}"),
    }
    let b = srx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(b.len(), 34, "status {b:?}");
    assert_eq!(b[0], b'r');
    assert_eq!(u64::from_be_bytes(b[1..9].try_into().unwrap()), 0x200);
    assert_eq!(u64::from_be_bytes(b[9..17].try_into().unwrap()), 0x180);
    assert_eq!(u64::from_be_bytes(b[17..25].try_into().unwrap()), 0x100);
    assert_eq!(b[33], 1);
    c.send_standby_status(StandbyStatus::default()).unwrap();
    srx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(
        c.receive_replication().unwrap_err(),
        Error::ReplicationEnded
    );
    c.end_replication().unwrap();

    c.start_replication("s", Lsn(0), &[]).unwrap();
    let e = c.end_replication().unwrap_err();
    assert_eq!(e.server().map(|s| s.message.as_str()), Some("late"), "{e}");
    let e = c.start_replication("x", Lsn(0), &[]).unwrap_err();
    assert_eq!(e.server().map(|s| s.code.as_str()), Some("42704"), "{e}");
    c.start_replication("s", Lsn(0), &[]).unwrap();
    let e = c.receive_replication().unwrap_err();
    assert_eq!(e.server().map(|s| s.code.as_str()), Some("57P01"), "{e}");
    assert!(!c.busy, "the connection is busy after the stream's error");
    assert_eq!(c.err(), None);
}

#[test]
fn replication_malformed() {
    let cases: Vec<(&str, fn(&mut Fake), &str)> = vec![
        ("empty", |f| f.send(b'd', &[]), "malformed CopyData"),
        (
            "short xlog",
            |f| f.send(b'd', &[b"w", &[1]]),
            "malformed XLogData",
        ),
        (
            "short keepalive",
            |f| f.send(b'd', &[b"k", &[1]]),
            "malformed PrimaryKeepalive",
        ),
        ("unexpected", |f| f.send(b'D', &[]), "unexpected"),
        ("closed", Fake::close, "EOF"),
    ];
    for (name, msg, want) in cases {
        let (mut conn, _srv) = repl_session("16.4", move |f| {
            f.read();
            f.send(b'W', &[&[0], &u16b(0)]);
            msg(f);
            f.until(b'X');
        });
        conn.start_replication("s", Lsn(0), &[]).unwrap();
        let e = conn.receive_replication().unwrap_err();
        assert!(e.to_string().contains(want), "{name}: {e}, want {want:?}");
        assert!(
            conn.receive_replication().is_err(),
            "{name}: a broken stream read"
        );
        assert!(
            conn.send_standby_status(StandbyStatus::default()).is_err(),
            "{name}: a status on a broken connection"
        );
        assert!(
            conn.end_replication().is_err(),
            "{name}: a broken stream ended"
        );
    }
    // START_REPLICATION answered with something else.
    let (mut conn, _srv) = repl_session("16.4", |f| {
        f.read();
        f.send(b'D', &[]);
        f.until(b'X');
    });
    let e = conn.start_replication("s", Lsn(0), &[]).unwrap_err();
    assert!(e.to_string().contains("unexpected"), "{e}");
    // end_replication on a connection whose writes fail.
    let (mut conn, _srv) = repl_session("16.4", |f| {
        f.read();
        f.send(b'W', &[&[0], &u16b(0)]);
        f.until(b'X');
    });
    conn.start_replication("s", Lsn(0), &[]).unwrap();
    conn.kill();
    assert!(conn.end_replication().is_err(), "no error");
}

/// `wait_replication`: false at its deadline and at a wake, the stream as it was; true once a
/// message is there, which the receive reads; an error out of a stream and on a broken one.
#[test]
fn replication_wait() {
    use std::time::Instant;
    let (mut c, _srv) = repl_session("16.4", |f| {
        f.read();
        f.send(b'W', &[&[0], &u16b(0)]);
        // The data once the client has sent a status.
        f.read();
        f.send(b'd', &[b"w", &u64b(1), &u64b(2), &u64b(3), b"I"]);
        f.send(b'd', &[b"k", &u64b(4), &u64b(5), &[0]]);
        f.until(b'X');
    });
    let soon = |ms: u64| Instant::now() + Duration::from_millis(ms);
    assert!(c.wait_replication(soon(10)).is_err(), "out of a stream");
    c.start_replication("s", Lsn(0), &[]).unwrap();
    let t = Instant::now();
    assert!(!c.wait_replication(soon(50)).unwrap());
    assert!(t.elapsed() >= Duration::from_millis(50));
    let w = c.waker();
    w.wake();
    assert!(!c.wait_replication(soon(10_000)).unwrap(), "a wake");
    assert_eq!(c.err(), None);
    c.send_standby_status(StandbyStatus::default()).unwrap();
    assert!(c.wait_replication(soon(10_000)).unwrap());
    match c.receive_replication().unwrap() {
        ReplicationMessage::XLogData(x) => assert_eq!(x.data, b"I"),
        m => panic!("{m:?}"),
    }
    // The keepalive came with it: there at once.
    let t = Instant::now();
    assert!(c.wait_replication(soon(10_000)).unwrap());
    assert!(t.elapsed() < Duration::from_secs(5));
    assert!(matches!(
        c.receive_replication().unwrap(),
        ReplicationMessage::Keepalive(_)
    ));
    c.kill();
    let _ = c.receive_replication();
    assert!(c.wait_replication(soon(10)).is_err(), "a broken stream");
}
