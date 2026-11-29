//! fit's `replica_test.go`.

use super::*;

#[test]
fn binlog_stream() {
    let srv = serve(|f| {
        f.login(FAKE_CAPS);
        let (c, body) = f.cmd();
        if c != COM_REGISTER_SLAVE || body != b"reg" {
            f.error(format!("command {c:x} {body:?}"));
        }
        f.ok(0, 0, 0);
        let (c, body) = f.cmd();
        if c != COM_BINLOG_DUMP_GTID || body != b"dump" {
            f.error(format!("command {c:x} {body:?}"));
        }
        f.write(&[0, b'e', b'1']);
        f.write(&[0, b'e', b'2']);
        f.write(&[0xfe, 0, 0, 0, 0]);
    });
    let mut c = dial_t(cfg(&srv.addr));
    assert!(c.read_event().is_err(), "an event before the stream");
    c.command(COM_REGISTER_SLAVE, b"reg").unwrap();
    c.start_binlog(COM_BINLOG_DUMP_GTID, b"dump").unwrap();
    assert_eq!(
        c.start_binlog(COM_BINLOG_DUMP, &[]).unwrap_err(),
        Error::Busy
    );
    assert_eq!(c.command(COM_REGISTER_SLAVE, &[]).unwrap_err(), Error::Busy);
    // Any other call too: the connection is the stream's.
    assert_eq!(c.ping().unwrap_err(), Error::Busy);
    assert_eq!(c.use_database("x").unwrap_err(), Error::Busy);
    assert!(matches!(c.query("SELECT 1", &[]), Err(Error::Busy)));
    for want in [&b"e1"[..], b"e2"] {
        assert_eq!(c.read_event().unwrap(), want);
    }
    assert_eq!(c.read_event().unwrap_err(), Error::Eof);
    assert!(c.read_event().is_err(), "a read after the stream's end");
    c.close().unwrap();
}

#[test]
fn binlog_stream_errors() {
    for (name, answer) in [
        (
            "refused",
            Some(
                &[
                    0xff, 0xd4, 0x04, b'#', b'H', b'Y', b'0', b'0', b'0', b'g', b'o', b'n', b'e',
                ][..],
            ),
        ),
        ("malformed", Some(&[7][..])),
        ("cut", None),
    ] {
        let srv = serve(move |f| {
            f.login(FAKE_CAPS);
            f.cmd();
            if let Some(a) = answer {
                f.write(a);
            }
        });
        let mut c = dial_t(cfg(&srv.addr));
        c.start_binlog(COM_BINLOG_DUMP, &[]).unwrap();
        let e = c.read_event().unwrap_err();
        if name == "refused" {
            assert_eq!(e.server().map(|s| s.code), Some(1236), "{e}");
        }
        assert!(c.err().is_some(), "{name}: the connection is still usable");
        assert!(
            c.start_binlog(COM_BINLOG_DUMP, &[]).is_err(),
            "{name}: a stream on a broken connection"
        );
    }
}

#[test]
fn start_binlog_write_fails() {
    let srv = serve(|f| f.login(FAKE_CAPS));
    let mut c = dial_t(cfg(&srv.addr));
    c.t.close();
    assert!(c.start_binlog(COM_BINLOG_DUMP, &[]).is_err());
}
