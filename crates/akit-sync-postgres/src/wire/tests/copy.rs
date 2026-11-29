//! fit's `copy_test.go`.

use std::io::Read;
use std::sync::{Mutex, mpsc};
use std::time::Duration;

use akit_sync::Value;

use super::super::Error;
use super::super::copy::COPY_FLUSH_BYTES;
use super::super::types::OID_TEXT;
use super::{cs, session, u16b};

/// A reader that fails.
struct ErrReader;

impl Read for ErrReader {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("the source failed"))
    }
}

/// A writer that fails.
struct FailWriter;

impl std::io::Write for FailWriter {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::Error::other("the disk is full"))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn copy_in() {
    let big: Vec<u8> = b"0123456789abcdef".repeat(10_000); // past a flush
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    let tx = Mutex::new(tx);
    let (mut c, _srv) = session(move |f| {
        let got = |d| {
            let _ = tx.lock().unwrap().send(d);
        };
        // A copy of rows written whole, and of a big write.
        f.read();
        f.row_desc(&[("ignored", OID_TEXT)]); // skipped before CopyInResponse
        f.send(b'G', &[&[0], &u16b(0)]);
        let (data, end) = f.read_copy();
        if end != b'c' {
            f.fail(format!("end {}", char::from(end)));
        }
        got(data);
        f.send(b'N', &[&cs("SNOTICE"), &cs("Mfine"), &[0]]);
        f.send(b'C', &[&cs("COPY 3")]);
        f.z();
        // One aborted, after data was written.
        f.read();
        f.send(b'G', &[&[0], &u16b(0)]);
        let (data, end) = f.read_copy();
        if end != b'f' {
            f.fail(format!("end {}", char::from(end)));
        }
        got(data);
        f.err_resp("57014", "COPY from stdin failed: no");
        f.z();
        // One the server refuses at its end.
        f.read();
        f.send(b'G', &[&[0], &u16b(0)]);
        f.read_copy();
        f.err_resp("22P02", "invalid input syntax");
        f.z();
        // A statement that is not a COPY, and one that fails.
        f.read();
        f.send(b'C', &[&cs("SELECT 0")]);
        f.z();
        f.read();
        f.err_resp("42P01", "no such table");
        f.z();
        // copy_from of a reader.
        f.read();
        f.send(b'G', &[&[0], &u16b(0)]);
        let (data, _) = f.read_copy();
        got(data);
        f.send(b'C', &[&cs("COPY 2")]);
        f.z();
        // copy_from of a reader that fails: aborted.
        f.read();
        f.send(b'G', &[&[0], &u16b(0)]);
        f.read_copy();
        f.err_resp("57014", "COPY from stdin failed");
        f.z();
        // A copy ended by an unexpected answer.
        f.read();
        f.send(b'G', &[&[0], &u16b(0)]);
        f.read_copy();
        f.send(b'D', &[]);
        f.until(b'X');
    });
    let recv = || rx.recv_timeout(Duration::from_secs(10)).unwrap();
    {
        let mut w = c.copy_in("COPY t FROM STDIN").unwrap();
        w.write_row(&[Value::Int(1), Value::String("a".into())])
            .unwrap();
        w.write(&big).unwrap();
        assert!(
            w.write_row(&[Value::Map(vec![])]).is_err(),
            "a map was written"
        );
        w.write_row(&[Value::Null, Value::String("b".into())])
            .unwrap();
        assert_eq!(w.close().unwrap(), 3);
        let mut want = b"1\ta\n".to_vec();
        want.extend_from_slice(&big);
        want.extend_from_slice(b"\\N\tb\n");
        assert!(recv() == want, "the data differs");
        assert!(w.write(b"x").is_err(), "a write after the end");
        assert!(w.close().is_err(), "a second close");
        assert_eq!(w.abort("late"), Ok(()), "an abort after the end");
    }
    {
        let mut w = c.copy_in("COPY t FROM STDIN").unwrap();
        w.write_row(&[Value::Int(2)]).unwrap();
        w.abort("no").unwrap();
        let data = recv();
        assert!(data.is_empty(), "aborted data sent: {data:?}");
    }
    {
        let mut w = c.copy_in("COPY t FROM STDIN").unwrap();
        let e = w.close().unwrap_err();
        assert_eq!(e.server().map(|s| s.code.as_str()), Some("22P02"), "{e}");
    }
    let e = c.copy_in("SELECT 0").unwrap_err();
    assert!(e.to_string().contains("not a COPY"), "{e}");
    let e = c.copy_in("COPY x FROM STDIN").unwrap_err();
    assert_eq!(e.server().map(|s| s.code.as_str()), Some("42P01"), "{e}");
    let n = c
        .copy_from("COPY t FROM STDIN", &mut &b"1\n2\n"[..])
        .unwrap();
    assert_eq!(n, 2);
    assert_eq!(recv(), b"1\n2\n");
    let mut src = (&b"1\n"[..]).chain(ErrReader);
    assert!(c.copy_from("COPY t FROM STDIN", &mut src).is_err());
    assert_eq!(c.err(), None);
    {
        let mut w = c.copy_in("COPY t FROM STDIN").unwrap();
        assert!(w.close().is_err());
    }
    assert!(c.err().is_some());
    assert!(
        c.copy_from("COPY t FROM STDIN", &mut &b""[..]).is_err(),
        "a copy on a broken connection"
    );
}

#[test]
fn copy_in_broken() {
    // The server goes away during the copy: writes, close and abort fail.
    for end in ["write", "close", "abort", "copyfrom"] {
        let (mut c, _srv) = session(|f| {
            f.read();
            f.send(b'G', &[&[0], &u16b(0)]);
            f.close();
        });
        let r: Result<(), Error> = {
            let mut w = c.copy_in("COPY t FROM STDIN").unwrap();
            w.c.kill();
            match end {
                "write" => w.write(&vec![0; COPY_FLUSH_BYTES]).map(|_| ()),
                "close" => w.close().map(|_| ()),
                "abort" => w.abort("x"),
                _ => Ok(()),
            }
        };
        let r = if end == "copyfrom" {
            c.copy_from("COPY", &mut &b"x"[..]).map(|_| ())
        } else {
            r
        };
        assert!(r.is_err(), "{end}: no error");
    }
    // The source fails and the server is gone: the copy fails.
    let (mut c, _srv) = session(|f| {
        f.read();
        f.send(b'G', &[&[0], &u16b(0)]);
        f.close();
    });
    let mut src = (&b"1\n"[..]).chain(ErrReader);
    assert!(c.copy_from("COPY", &mut src).is_err(), "no error");
}

#[test]
fn copy_to() {
    let (mut c, _srv) = session(|f| {
        f.read();
        f.send(b'H', &[&[0], &u16b(0)]);
        f.send(b'd', &[b"1\n"]);
        f.send(b'd', &[b"2\n"]);
        f.send(b'c', &[]);
        f.send(b'C', &[&cs("COPY 2")]);
        f.z();
        // Not a COPY TO: rows are skipped, a CopyIn refused.
        f.read();
        f.row_desc(&[("a", OID_TEXT)]);
        f.data_row(&[Some(b"x")]);
        f.send(b'I', &[]);
        f.send(b'G', &[&[0], &u16b(0)]);
        f.read();
        f.err_resp("57014", "COPY from stdin failed");
        f.z();
        // The writer fails.
        f.read();
        f.send(b'H', &[&[0], &u16b(0)]);
        f.send(b'd', &[b"1\n"]);
        f.until(b'X');
    });
    let mut out = Vec::new();
    assert_eq!(c.copy_to("COPY t TO STDOUT", &mut out).unwrap(), 2);
    assert_eq!(out, b"1\n2\n");
    let e = c.copy_to("COPY t FROM STDIN", &mut out).unwrap_err();
    assert!(e.server().is_some(), "{e}");
    assert!(c.copy_to("COPY t TO STDOUT", &mut FailWriter).is_err());
    assert!(c.err().is_some());
    assert!(
        c.copy_to("x", &mut out).is_err(),
        "a copy on a broken connection"
    );

    let (mut c, _srv) = session(|f| {
        f.read();
        f.send(b'?', &[]);
        f.until(b'X');
    });
    let e = c.copy_to("x", &mut out).unwrap_err();
    assert!(e.to_string().contains("unexpected"), "{e}");

    let (mut c, _srv) = session(|f| {
        f.read();
        f.send(b'G', &[&[0], &u16b(0)]);
        f.close();
    });
    std::thread::sleep(Duration::from_millis(50));
    c.kill();
    assert!(c.copy_to("x", &mut out).is_err(), "no error");

    let (mut c, _srv) = session(|f| {
        f.read();
        f.send(b'?', &[]);
        f.until(b'X');
    });
    let e = c.copy_in("x").unwrap_err();
    assert!(e.to_string().contains("unexpected"), "{e}");
}
