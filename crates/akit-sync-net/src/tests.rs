//! The streams against a server of the test's own (a `std` listener on a thread), on an engine
//! of their own.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use akit_sync::Ctx;

use super::{Dial, Io, Limits, Net, NetError, Stream, host_port, io_error};

/// A listener whose one connection is handed to `serve` on a thread of its own.
fn server(serve: impl FnOnce(TcpStream) + Send + 'static) -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    thread::spawn(move || {
        if let Ok((s, _)) = l.accept() {
            s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
            serve(s);
        }
    });
    addr
}

fn dial(net: &Net, addr: SocketAddr, limits: Limits) -> Stream {
    let d = Dial {
        address: addr.to_string(),
        limits,
        ..Dial::default()
    };
    Stream::dial(net, &d, &Ctx::new(), soon(10)).unwrap()
}

fn soon(secs: u64) -> Instant {
    Instant::now() + Duration::from_secs(secs)
}

/// A line: what comes before `\n`.
fn line(data: &[u8]) -> Result<Option<(String, usize)>, String> {
    Ok(data
        .iter()
        .position(|b| *b == b'\n')
        .map(|i| (String::from_utf8_lossy(&data[..i]).into_owned(), i + 1)))
}

/// `close_after_send`: what was queued last (a goodbye) reaches the server before the close,
/// and the stream reads as closed at once.
#[test]
fn close_after_send_writes_first() {
    let net = Net::own().unwrap();
    let (tx, rx) = mpsc::channel();
    let addr = server(move |mut s| {
        let mut got = Vec::new();
        let _ = s.read_to_end(&mut got);
        let _ = tx.send(got);
    });
    let st = dial(&net, addr, Limits::default());
    let big = vec![7u8; 4 << 20];
    st.send(&big).unwrap();
    st.send(b"bye").unwrap();
    st.close_after_send();
    assert!(st.broken().is_some());
    assert!(st.send(b"x").is_err());
    // Dropped at once, the stream's own close does not cut what was queued.
    drop(st);
    let got = rx.recv_timeout(Duration::from_secs(30)).unwrap();
    assert_eq!(got.len(), big.len() + 3);
    assert!(got.ends_with(b"bye"));
}

#[test]
fn request_and_reply() {
    let net = Net::own().unwrap();
    let addr = server(|mut s| {
        let mut buf = [0u8; 64];
        let n = s.read(&mut buf).unwrap();
        s.write_all(&buf[..n]).unwrap();
        s.write_all(b"two\n").unwrap();
        // Closes only once the client has said it is done, so that the connection is open
        // while the client checks it.
        let mut bye = [0u8; 1];
        let _ = s.read(&mut bye);
    });
    let st = dial(&net, addr, Limits::default());
    st.send(b"one\n").unwrap();
    let ctx = Ctx::new();
    assert_eq!(st.read(&ctx, soon(10), line).unwrap(), "one");
    assert_eq!(st.read(&ctx, soon(10), line).unwrap(), "two");
    assert!(st.broken().is_none());
    st.send(b"!").unwrap();
    // The server closes: a read waiting for more says why.
    let e = st.read(&ctx, soon(10), line).unwrap_err();
    assert!(matches!(e, NetError::Broken(_)), "{e:?}");
    assert!(st.broken().is_some());
    assert!(st.send(b"x").is_err());
}

/// A server that answers and closes at once, maybe before the dialler looks: the dial
/// succeeds, and what it sent is read.
#[test]
fn a_server_that_answers_and_closes_at_once() {
    let net = Net::own().unwrap();
    for _ in 0..20 {
        let addr = server(|mut s| s.write_all(b"hello\n").unwrap());
        let st = dial(&net, addr, Limits::default());
        assert_eq!(st.read(&Ctx::new(), soon(10), line).unwrap(), "hello");
    }
}

#[test]
fn refused_and_bad_addresses() {
    let net = Net::own().unwrap();
    let addr = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap()
    };
    let d = Dial {
        address: addr.to_string(),
        ..Dial::default()
    };
    let e = Stream::dial(&net, &d, &Ctx::new(), soon(10)).unwrap_err();
    assert!(matches!(e, NetError::Broken(_)), "{e:?}");
    for bad in ["nohost", ":80", "h:port", "[::1"] {
        let d = Dial {
            address: bad.into(),
            ..Dial::default()
        };
        assert!(
            matches!(
                Stream::dial(&net, &d, &Ctx::new(), soon(1)),
                Err(NetError::Broken(_))
            ),
            "{bad}"
        );
    }
    assert_eq!(host_port("[::1]:5432").unwrap(), ("::1".to_owned(), 5432));
    assert_eq!(host_port("db:3306").unwrap(), ("db".to_owned(), 3306));
}

#[test]
fn a_deadline_or_the_pipeline_ends_a_wait() {
    let net = Net::own().unwrap();
    let (tx, rx) = mpsc::channel::<()>();
    let addr = server(move |s| {
        // Says nothing until the test ends.
        let _ = rx.recv_timeout(Duration::from_secs(30));
        drop(s);
    });
    let st = dial(&net, addr, Limits::default());
    let ctx = Ctx::new();
    let t = Instant::now();
    let e = st
        .read(&ctx, Instant::now() + Duration::from_millis(100), line)
        .unwrap_err();
    assert_eq!(e, NetError::Timeout);
    assert!(t.elapsed() >= Duration::from_millis(100));
    // A timeout breaks the connection: what is in flight is unknown.
    assert!(st.broken().is_some());

    let addr2 = server(|s| {
        thread::sleep(Duration::from_millis(1));
        let mut b = [0u8; 1];
        let _ = (&s).read(&mut b);
    });
    let st = dial(&net, addr2, Limits::default());
    let ctx = Ctx::new();
    let c2 = ctx.clone();
    let stopper = thread::spawn(move || {
        thread::sleep(Duration::from_millis(50));
        c2.cancel();
    });
    let t = Instant::now();
    assert_eq!(
        st.read(&ctx, soon(30), line).unwrap_err(),
        NetError::Stopped
    );
    assert!(t.elapsed() < Duration::from_secs(10));
    stopper.join().unwrap();
    drop(tx);
}

#[test]
fn the_inbox_is_bounded_and_holds_reads() {
    let net = Net::own().unwrap();
    let addr = server(|mut s| {
        // 4 MiB in lines of 1 KiB, as fast as the client takes them.
        let l = [b'a'; 1023];
        for _ in 0..4096 {
            if s.write_all(&l).and_then(|()| s.write_all(b"\n")).is_err() {
                return;
            }
        }
    });
    let limits = Limits {
        max_inbox: 512 << 10,
        hold_at: 64 << 10,
        ..Limits::default()
    };
    let st = dial(&net, addr, limits);
    let ctx = Ctx::new();
    // Read slowly: the inbox stays under its bound, its reads held past hold_at.
    thread::sleep(Duration::from_millis(200));
    assert!(st.pending() <= 512 << 10, "{}", st.pending());
    for _ in 0..4096 {
        let l = st.read(&ctx, soon(10), line).unwrap();
        assert_eq!(l.len(), 1023);
    }

    // A reply past max_inbox closes the connection, saying so.
    let addr = server(|mut s| {
        let _ = s.write_all(&vec![b'x'; 256 << 10]);
    });
    let limits = Limits {
        max_inbox: 64 << 10,
        hold_at: 128 << 10,
        ..Limits::default()
    };
    let st = dial(&net, addr, limits);
    let e = st.read(&ctx, soon(10), line).unwrap_err();
    assert!(
        matches!(&e, NetError::Broken(w) if w.contains("larger than")),
        "{e:?}"
    );
}

#[test]
fn a_parse_error_breaks_the_connection() {
    let net = Net::own().unwrap();
    let addr = server(|mut s| {
        s.write_all(b"junk\n").unwrap();
        thread::sleep(Duration::from_millis(200));
    });
    let st = dial(&net, addr, Limits::default());
    let e = st
        .read::<()>(&Ctx::new(), soon(10), |_| Err("not the protocol".into()))
        .unwrap_err();
    assert_eq!(e, NetError::Broken("not the protocol".into()));
    assert!(st.broken().is_some());
}

#[test]
fn io_reads_and_writes() {
    let net = Net::own().unwrap();
    let addr = server(|mut s| {
        let mut got = vec![0u8; 100_000];
        s.read_exact(&mut got).unwrap();
        s.write_all(&got).unwrap();
    });
    let st = dial(&net, addr, Limits::default());
    let ctx = Ctx::new();
    let mut io: Io = st.into_io(&ctx, Duration::from_secs(10));
    let data: Vec<u8> = (0..100_000u32).map(|i| (i % 251) as u8).collect();
    io.write_all(&data).unwrap();
    let mut back = vec![0u8; data.len()];
    io.read_exact(&mut back).unwrap();
    assert_eq!(back, data);
    // The server closed: the end of the stream.
    let mut rest = Vec::new();
    assert_eq!(io.read_to_end(&mut rest).unwrap(), 0);
}

#[test]
fn a_write_waits_for_a_slow_server() {
    let net = Net::own().unwrap();
    let (go_tx, go_rx) = mpsc::channel::<()>();
    let (done_tx, done_rx) = mpsc::channel::<usize>();
    let addr = server(move |mut s| {
        // Reads nothing until told, then everything.
        let _ = go_rx.recv_timeout(Duration::from_secs(30));
        let mut n = 0usize;
        let mut b = vec![0u8; 64 << 10];
        while let Ok(k) = s.read(&mut b) {
            if k == 0 {
                break;
            }
            n += k;
        }
        let _ = done_tx.send(n);
    });
    let limits = Limits {
        max_queued: 64 << 10,
        ..Limits::default()
    };
    let st = dial(&net, addr, limits);
    let ctx = Ctx::new();
    let mut io = st.into_io(&ctx, Duration::from_millis(300));
    // Past the socket's buffers and max_queued, a write waits: with the server not reading,
    // until its timeout, which breaks the stream.
    let chunk = vec![7u8; 256 << 10];
    let mut written = 0usize;
    let e = loop {
        match io.write(&chunk) {
            Ok(n) => written += n,
            Err(e) => break e,
        }
        assert!(written < 1 << 30, "a write never waited");
    };
    assert_eq!(e.kind(), std::io::ErrorKind::TimedOut, "{e}");
    go_tx.send(()).unwrap();
    let _ = done_rx.recv_timeout(Duration::from_secs(30));

    // A server that reads: a large write goes through.
    let (done_tx, done_rx) = mpsc::channel::<usize>();
    let addr = server(move |mut s| {
        let mut n = 0usize;
        let mut b = vec![0u8; 64 << 10];
        while n < 8 << 20 {
            match s.read(&mut b) {
                Ok(0) | Err(_) => break,
                Ok(k) => n += k,
            }
        }
        let _ = done_tx.send(n);
    });
    let st = dial(&net, addr, limits);
    let mut io = st.into_io(&ctx, Duration::from_secs(10));
    for _ in 0..32 {
        io.write_all(&chunk).unwrap();
    }
    assert_eq!(
        done_rx.recv_timeout(Duration::from_secs(30)).unwrap(),
        8 << 20
    );
}

#[test]
fn a_stream_takes_its_hooks_back() {
    let net = Net::own().unwrap();
    let ctx = Ctx::new();
    for _ in 0..20 {
        let addr = server(|s| {
            let mut b = [0u8; 1];
            let _ = (&s).read(&mut b);
        });
        let d = Dial {
            address: addr.to_string(),
            ..Dial::default()
        };
        let st = Stream::dial(&net, &d, &ctx, soon(10)).unwrap();
        st.send(b"x").unwrap();
        drop(st);
    }
    assert_eq!(ctx.hook_count(), 0);
}

/// A server that answers and closes before the client's next write: the write succeeds, as a
/// socket's does, and the client reads the answer, then the end (PostgreSQL's refused password).
#[test]
fn an_answer_before_a_close_is_read_after_a_write() {
    let net = Net::own().unwrap();
    let addr = server(|mut s| {
        let mut b = [0u8; 5];
        s.read_exact(&mut b).unwrap();
        s.write_all(b"refused\n").unwrap();
    });
    let st = dial(&net, addr, Limits::default());
    let ctx = Ctx::new();
    let mut io = st.into_io(&ctx, Duration::from_secs(10));
    io.write_all(b"hello").unwrap();
    // Wait until the server has answered and closed.
    let t = Instant::now();
    while io.stream().broken().is_none() {
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "the server never closed"
        );
        thread::sleep(Duration::from_millis(5));
    }
    io.write_all(b"more").unwrap();
    let mut got = String::new();
    io.read_to_string(&mut got).unwrap();
    assert_eq!(got, "refused\n");
}

/// A stream keeps the engine it was dialled by: a caller that let its `Net` go (an engine of
/// its own, as `akit sync run` and the tests have) still talks on it after the engine's
/// shutdown would have closed it.
#[test]
fn a_stream_keeps_its_engine() {
    let addr = server(|mut s| {
        let mut b = [0u8; 4];
        s.read_exact(&mut b).unwrap();
        s.write_all(b"pong\n").unwrap();
        let mut bye = [0u8; 1];
        let _ = s.read(&mut bye);
    });
    let st = dial(&Net::own().unwrap(), addr, Limits::default());
    thread::sleep(Duration::from_millis(1500));
    st.send(b"ping").unwrap();
    assert_eq!(st.read(&Ctx::new(), soon(10), line).unwrap(), "pong");
    assert!(st.broken().is_none());
    st.send(b"!").unwrap();
}

#[test]
fn io_errors() {
    for (e, kind) in [
        (NetError::Timeout, std::io::ErrorKind::TimedOut),
        (NetError::Stopped, std::io::ErrorKind::ConnectionAborted),
        (NetError::Broken("x".into()), std::io::ErrorKind::BrokenPipe),
    ] {
        let io = io_error(e.clone());
        assert_eq!(io.kind(), kind);
        assert_eq!(super::net_error(&io), Some(&e));
    }
    assert_eq!(super::net_error(&std::io::Error::other("x")), None);
}

/// A pipeline that stops ends a `read_exact` and a `write_all` at once: they retry an
/// `Interrupted`, never the error a stop gives.
#[test]
fn a_stop_ends_read_exact_and_write_all() {
    let net = Net::own().unwrap();
    let (tx, rx) = mpsc::channel::<()>();
    let addr = server(move |s| {
        let _ = rx.recv_timeout(Duration::from_secs(30));
        drop(s);
    });
    let st = dial(&net, addr, Limits::default());
    let ctx = Ctx::new();
    let mut io = st.into_io(&ctx, Duration::from_secs(30));
    let c2 = ctx.clone();
    let stopper = thread::spawn(move || {
        thread::sleep(Duration::from_millis(50));
        c2.cancel();
    });
    let t = Instant::now();
    let mut b = [0u8; 4];
    let e = io.read_exact(&mut b).unwrap_err();
    assert_eq!(super::net_error(&e), Some(&NetError::Stopped));
    let e = io.write_all(b"x").unwrap_err();
    assert_eq!(super::net_error(&e), Some(&NetError::Stopped));
    assert!(t.elapsed() < Duration::from_secs(10));
    stopper.join().unwrap();
    drop(tx);
}

#[test]
fn an_interrupt_ends_a_read_and_leaves_the_stream_usable() {
    let net = Net::own().unwrap();
    let (tx, rx) = mpsc::channel::<()>();
    let addr = server(move |mut s| {
        // Nothing until the client was interrupted, then a line, then an echo.
        let _ = rx.recv_timeout(Duration::from_secs(30));
        s.write_all(b"late\n").unwrap();
        let mut b = [0u8; 64];
        if let Ok(n) = s.read(&mut b) {
            let _ = s.write_all(&b[..n]);
        }
    });
    let st = dial(&net, addr, Limits::default());
    let ctx = Ctx::new();
    let intr = st.interrupter();
    let t = thread::spawn(move || {
        thread::sleep(Duration::from_millis(50));
        intr.interrupt();
    });
    let start = Instant::now();
    assert_eq!(
        st.read(&ctx, soon(10), line).unwrap_err(),
        NetError::Interrupted
    );
    assert!(start.elapsed() < Duration::from_secs(5));
    t.join().unwrap();
    assert!(st.broken().is_none());
    // Reported once: the next read waits, and takes what comes.
    tx.send(()).unwrap();
    assert_eq!(st.read(&ctx, soon(10), line).unwrap(), "late");
    st.send(b"again\n").unwrap();
    assert_eq!(st.read(&ctx, soon(10), line).unwrap(), "again");
}

#[test]
fn an_interrupt_before_a_wait_ends_the_next() {
    let net = Net::own().unwrap();
    let (tx, rx) = mpsc::channel::<()>();
    let addr = server(move |mut s| {
        let _ = rx.recv_timeout(Duration::from_secs(30));
        s.write_all(b"one\n").unwrap();
        let mut b = [0u8; 8];
        let _ = s.read(&mut b);
    });
    let st = dial(&net, addr, Limits::default());
    let ctx = Ctx::new();
    st.interrupter().interrupt();
    assert_eq!(
        st.read(&ctx, soon(10), line).unwrap_err(),
        NetError::Interrupted
    );
    // A reply already there is taken before an interrupt is reported.
    tx.send(()).unwrap();
    assert_eq!(st.read(&ctx, soon(10), line).unwrap(), "one");
    st.interrupter().interrupt();
    assert_eq!(
        st.read(&ctx, soon(10), line).unwrap_err(),
        NetError::Interrupted
    );
    assert!(st.broken().is_none());
    // An interrupter outliving its stream does nothing.
    let intr = st.interrupter();
    drop(st);
    intr.interrupt();
}

#[test]
fn an_interrupt_as_io() {
    let net = Net::own().unwrap();
    let (go_tx, go_rx) = mpsc::channel::<()>();
    let addr = server(move |mut s| {
        // Reads nothing until told, then all.
        let _ = go_rx.recv_timeout(Duration::from_secs(30));
        let mut b = vec![0u8; 64 << 10];
        while matches!(s.read(&mut b), Ok(n) if n > 0) {}
    });
    let limits = Limits {
        max_queued: 64 << 10,
        ..Limits::default()
    };
    let st = dial(&net, addr, limits);
    let ctx = Ctx::new();
    let mut io = st.into_io(&ctx, Duration::from_secs(10));
    // A read: WouldBlock, the stream usable.
    io.interrupter().interrupt();
    let mut b = [0u8; 4];
    let e = io.read(&mut b).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::WouldBlock);
    assert_eq!(super::net_error(&e), Some(&NetError::Interrupted));
    assert_eq!(
        io_error(NetError::Interrupted).kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert!(io.stream().broken().is_none());
    // A write waiting for its queue to drain: the interrupt ends the wait, its bytes queued.
    let chunk = vec![7u8; 256 << 10];
    let intr = io.interrupter();
    let sent = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let sent2 = std::sync::Arc::clone(&sent);
    let t = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        // Marked first: a write returning after the mark is the one interrupted, or ran
        // without waiting.
        sent2.store(true, std::sync::atomic::Ordering::SeqCst);
        intr.interrupt();
    });
    let start = Instant::now();
    let mut written = 0usize;
    // Writes until one returns after the interrupt: the one waiting then, or the next to wait.
    loop {
        let after = sent.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(io.write(&chunk).unwrap(), chunk.len());
        written += chunk.len();
        assert!(written < 1 << 30, "a write never waited");
        if after || sent.load(std::sync::atomic::Ordering::SeqCst) {
            break;
        }
    }
    t.join().unwrap();
    assert!(start.elapsed() < Duration::from_secs(5));
    assert!(io.stream().broken().is_none());
    go_tx.send(()).unwrap();
}

#[test]
fn a_stopped_context_still_closes() {
    let net = Net::own().unwrap();
    let addr = server(|mut s| {
        let mut b = [0u8; 8];
        let _ = s.read(&mut b);
    });
    let st = dial(&net, addr, Limits::default());
    let ctx = Ctx::new();
    let c2 = ctx.clone();
    let t = thread::spawn(move || {
        thread::sleep(Duration::from_millis(50));
        c2.cancel();
    });
    // An interrupter at hand changes nothing: a stopped context closes the stream.
    let _intr = st.interrupter();
    assert_eq!(
        st.read(&ctx, soon(10), line).unwrap_err(),
        NetError::Stopped
    );
    t.join().unwrap();
    assert!(st.broken().is_some());
}

#[test]
fn a_context_ends_only_the_waits_made_under_it() {
    let net = Net::own().unwrap();
    let addr = server(|mut s| {
        // Echoes lines until the client goes.
        let mut b = [0u8; 64];
        while let Ok(n) = s.read(&mut b) {
            if n == 0 || s.write_all(&b[..n]).is_err() {
                return;
            }
        }
    });
    let st = dial(&net, addr, Limits::default());
    // Used under a run's context A, which ends while no wait is under way.
    let a = Ctx::new();
    st.send(b"one\n").unwrap();
    assert_eq!(st.read(&a, soon(10), line).unwrap(), "one");
    a.cancel();
    assert!(st.broken().is_none());
    // The next run's context B: the pooled connection goes on.
    let b = Ctx::new();
    st.send(b"two\n").unwrap();
    assert_eq!(st.read(&b, soon(10), line).unwrap(), "two");
    st.flush(&b, soon(10)).unwrap();
    let mut io = st.into_io(&b, Duration::from_secs(10));
    io.write_all(b"three\n").unwrap();
    let mut got = [0u8; 6];
    io.read_exact(&mut got).unwrap();
    assert_eq!(&got, b"three\n");
    // A context ending during a wait made under it still stops it, and breaks the stream.
    let st = dial(&net, addr_of_silent(), Limits::default());
    let c = Ctx::new();
    let c2 = c.clone();
    let t = thread::spawn(move || {
        thread::sleep(Duration::from_millis(50));
        c2.cancel();
    });
    assert_eq!(st.read(&c, soon(10), line).unwrap_err(), NetError::Stopped);
    t.join().unwrap();
    assert!(st.broken().is_some());
}

/// A server that reads and says nothing.
fn addr_of_silent() -> SocketAddr {
    server(|mut s| {
        let mut b = [0u8; 64];
        while matches!(s.read(&mut b), Ok(n) if n > 0) {}
    })
}

/// A server certificate the handshake refuses is a TLS error that says why, not a connection
/// the server closed.
#[test]
fn an_untrusted_certificate_is_a_tls_error() {
    use akio::tls::{Certificate, ClientConfig, PrivateKey, RootCerts, ServerConfig, stream};
    let (cert, key) = akio_x509::generate_simple_self_signed(["127.0.0.1"]).unwrap();
    let chain = Certificate::from_pem(cert.to_pem().as_bytes()).unwrap();
    let k = PrivateKey::from_pem(key.to_pkcs8_pem().as_bytes()).unwrap();
    let scfg = ServerConfig::builder(chain, k).build().unwrap();
    let addr = server(move |s| {
        let mut t = stream::Stream::server(&scfg, s);
        let _ = t.handshake();
    });
    let net = Net::own().unwrap();
    let d = Dial {
        address: addr.to_string(),
        tls: Some(
            ClientConfig::builder()
                .roots(RootCerts::empty())
                .build()
                .unwrap(),
        ),
        ..Dial::default()
    };
    let e = match Stream::dial(&net, &d, &Ctx::new(), soon(10)) {
        Err(e) => e,
        Ok(st) => st
            .read(&Ctx::new(), soon(10), line)
            .map(|_| ())
            .unwrap_err(),
    };
    let NetError::Broken(why) = e else {
        panic!("{e:?}")
    };
    assert!(
        why.starts_with("TLS: server certificate not trusted"),
        "{why}"
    );
}

/// `wait` returns at its deadline and at a wake without breaking the connection, at once when
/// something has arrived or the connection closed, and a wake before it is kept for it.
#[test]
fn wait_and_wake() {
    let net = Net::own().unwrap();
    let (go, gone) = mpsc::channel::<()>();
    let addr = server(move |mut s| {
        gone.recv_timeout(Duration::from_secs(30)).unwrap();
        s.write_all(b"hi\n").unwrap();
        gone.recv_timeout(Duration::from_secs(30)).unwrap();
    });
    let st = dial(&net, addr, Limits::default());
    let ctx = Ctx::new();
    // Nothing there: the deadline.
    let t = Instant::now();
    assert!(!st.wait(&ctx, Instant::now() + Duration::from_millis(50)));
    assert!(t.elapsed() >= Duration::from_millis(50));
    assert!(st.broken().is_none());
    // A wake from another thread, and one before the wait.
    let w = st.waker();
    let w2 = w.clone();
    let h = thread::spawn(move || {
        thread::sleep(Duration::from_millis(20));
        w2.wake();
    });
    assert!(!st.wait(&ctx, soon(10)));
    h.join().unwrap();
    w.wake();
    let t = Instant::now();
    assert!(!st.wait(&ctx, soon(10)));
    assert!(t.elapsed() < Duration::from_secs(5));
    assert!(st.broken().is_none());
    // Data: at once, and the read has it.
    go.send(()).unwrap();
    assert!(st.wait(&ctx, soon(10)));
    assert_eq!(st.read(&ctx, soon(10), line).unwrap(), "hi");
    // The server closes: at once.
    go.send(()).unwrap();
    assert!(st.wait(&ctx, soon(10)));
    assert!(st.read(&ctx, soon(10), line).is_err());
    // A context done: at once.
    let done = Ctx::new();
    done.cancel();
    assert!(st.wait(&done, soon(10)));
    // A waker outliving its stream does nothing.
    drop(st);
    w.wake();
}

/// A reader that takes what has arrived after each `wait`, never waiting in `read`, gets all of
/// a burst larger than `hold_at`: `wait` lets the reads the full inbox held go on once it is
/// empty (I185's interop: a PostgreSQL source's pump stalled, its server's large transaction
/// held, until its silence check broke the connection).
#[test]
fn wait_resumes_held_reads() {
    const N: usize = 4 << 20;
    let net = Net::own().unwrap();
    let addr = server(|mut s| {
        let chunk = vec![b'x'; 64 << 10];
        let mut sent = 0;
        while sent < N {
            if s.write_all(&chunk).is_err() {
                return;
            }
            sent += chunk.len();
        }
        let mut bye = [0u8; 1];
        let _ = s.read(&mut bye);
    });
    let limits = Limits {
        hold_at: 16 << 10,
        max_inbox: 1 << 20,
        ..Limits::default()
    };
    let st = dial(&net, addr, limits);
    let ctx = Ctx::new();
    let mut got = 0;
    while got < N {
        assert!(
            st.wait(&ctx, soon(10)),
            "{got} of {N} bytes, then nothing: the held reads stayed held"
        );
        got += st
            .read(&ctx, soon(10), |d| Ok(Some((d.len(), d.len()))))
            .unwrap();
    }
    assert_eq!(got, N);
}
