//! An in-process stand-in for Redis (fit's `fake_test.go`), enough of it for the connectors:
//! streams (`XADD`, `XREAD`, `XREVRANGE`, `XLEN`, `XRANGE`), strings (`SET`, `GET`), hashes
//! (`HSET`, `HGETALL`), `DEL`, `PEXPIRE`, `PTTL`, `MULTI` and `EXEC`, in RESP2 or RESP3 as the
//! client says `HELLO`. It speaks RESP byte for byte through the [`Transport`] a client is given,
//! so the client's encoding and parsing run as against a real server. The real servers'
//! behaviour is the interop tests', against Redis and Valkey in Docker.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::type_complexity,
    clippy::unwrap_used
)]

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use akit_sync::Ctx;

use crate::client::{Dialer, NetError, Parse, Transport};
use crate::resp::Reply;
use crate::{lock, parse_id};

#[derive(Clone)]
pub(crate) struct Entry {
    pub(crate) ms: u64,
    pub(crate) seq: u64,
    pub(crate) fields: Vec<Vec<u8>>,
}

impl Entry {
    pub(crate) fn id(&self) -> String {
        format!("{}-{}", self.ms, self.seq)
    }
}

type Inject = Box<dyn Fn(&[String]) -> Option<String> + Send>;

#[derive(Default)]
pub(crate) struct State {
    pub(crate) streams: HashMap<String, Vec<Entry>>,
    pub(crate) strs: HashMap<String, Vec<u8>>,
    pub(crate) hashes: HashMap<String, Vec<(Vec<u8>, Vec<u8>)>>,
    pub(crate) ttls: HashMap<String, i64>,
    pub(crate) cmds: Vec<String>,
    /// Answers `HELLO` as a server older than Redis 6.
    pub(crate) no_hello: bool,
    /// When it returns a reply, a command is answered with that raw reply instead.
    inject: Option<Inject>,
    /// Dials refused with this error.
    pub(crate) refuse: Option<String>,
    /// Connections dialled.
    pub(crate) dials: usize,
    /// The generation of connections: those of an older one are cut.
    generation: u64,
}

#[derive(Clone, Default)]
pub(crate) struct Server(Arc<(Mutex<State>, Condvar)>);

fn bulk(v: &[u8]) -> Vec<u8> {
    let mut b = format!("${}\r\n", v.len()).into_bytes();
    b.extend_from_slice(v);
    b.extend_from_slice(b"\r\n");
    b
}

fn arr(elems: &[Vec<u8>]) -> Vec<u8> {
    let mut b = format!("*{}\r\n", elems.len()).into_bytes();
    for e in elems {
        b.extend_from_slice(e);
    }
    b
}

fn integer(n: i64) -> Vec<u8> {
    format!(":{n}\r\n").into_bytes()
}

const WRONG_TYPE: &str = "-WRONGTYPE Operation against a key holding the wrong kind of value\r\n";

fn entries(st: &[Entry]) -> Vec<u8> {
    let out: Vec<Vec<u8>> = st
        .iter()
        .map(|e| {
            let fs: Vec<Vec<u8>> = e.fields.iter().map(|f| bulk(f)).collect();
            arr(&[bulk(e.id().as_bytes()), arr(&fs)])
        })
        .collect();
    arr(&out)
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

impl Server {
    pub(crate) fn state(&self) -> std::sync::MutexGuard<'_, State> {
        lock(&self.0.0)
    }

    pub(crate) fn sent(&self) -> Vec<String> {
        self.state().cmds.clone()
    }

    pub(crate) fn reset(&self) {
        self.state().cmds.clear();
    }

    pub(crate) fn set_inject(&self, f: Option<Inject>) {
        self.state().inject = f;
    }

    /// Cuts every connection open now.
    pub(crate) fn cut(&self) {
        let mut s = self.state();
        s.generation = s.generation.saturating_add(1);
    }

    pub(crate) fn dialer(&self) -> Box<dyn Dialer> {
        Box::new(self.clone())
    }

    /// Adds an entry as the client's XADD would, for the tests.
    pub(crate) fn add(&self, stream: &str, ms: u64, seq: u64, fields: &[&str]) {
        self.state()
            .streams
            .entry(stream.to_owned())
            .or_default()
            .push(Entry {
                ms,
                seq,
                fields: fields.iter().map(|f| f.as_bytes().to_vec()).collect(),
            });
        self.0.1.notify_all();
    }

    fn run(&self, args: &[Vec<u8>], resp3: bool) -> Vec<u8> {
        let sargs: Vec<String> = args
            .iter()
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect();
        if let Some(f) = &self.state().inject {
            if let Some(r) = f(&sargs) {
                return r.into_bytes();
            }
        }
        let null: &[u8] = if resp3 { b"_\r\n" } else { b"$-1\r\n" };
        let cmd = sargs
            .first()
            .map(|s| s.to_ascii_uppercase())
            .unwrap_or_default();
        let arg = |i: usize| sargs.get(i).cloned().unwrap_or_default();
        if cmd == "XREAD" {
            return self.xread(&sargs, resp3, null);
        }
        let mut s = self.state();
        match cmd.as_str() {
            "XADD" => {
                let key = arg(1);
                if s.strs.contains_key(&key) {
                    return WRONG_TYPE.as_bytes().to_vec();
                }
                let mut i = 2;
                if arg(i) == "MAXLEN" {
                    i += 3;
                }
                let st = s.streams.entry(key).or_default();
                let mut e = Entry {
                    ms: 0,
                    seq: 0,
                    fields: args.get(i + 1..).unwrap_or_default().to_vec(),
                };
                if arg(i) == "*" {
                    e.ms = now_ms();
                    if let Some(last) = st.last() {
                        if e.ms <= last.ms {
                            e.ms = last.ms;
                            e.seq = last.seq + 1;
                        }
                    }
                } else {
                    let (ms, seq) = parse_id(&arg(i)).unwrap_or((0, 0));
                    (e.ms, e.seq) = (ms, seq);
                    if ms == 0 && seq == 0 {
                        return b"-ERR The ID specified in XADD must be greater than 0-0\r\n"
                            .to_vec();
                    }
                    if let Some(last) = st.last() {
                        if ms < last.ms || ms == last.ms && seq <= last.seq {
                            return b"-ERR The ID specified in XADD is equal or smaller than the target stream top item\r\n".to_vec();
                        }
                    }
                }
                let id = e.id();
                st.push(e);
                drop(s);
                self.0.1.notify_all();
                bulk(id.as_bytes())
            }
            "XLEN" => {
                integer(i64::try_from(s.streams.get(&arg(1)).map_or(0, Vec::len)).unwrap_or(0))
            }
            "XRANGE" | "XREVRANGE" => {
                let mut st = s.streams.get(&arg(1)).cloned().unwrap_or_default();
                if cmd == "XREVRANGE" {
                    st.reverse();
                }
                if sargs.len() > 5 {
                    let n: usize = arg(5).parse().unwrap_or(0);
                    st.truncate(n);
                }
                entries(&st)
            }
            "SET" => {
                let key = arg(1);
                if sargs.len() > 3 {
                    let ms: i64 = arg(4).parse().unwrap_or(0);
                    s.ttls.insert(key.clone(), ms);
                } else {
                    s.ttls.remove(&key);
                }
                s.hashes.remove(&key);
                s.strs.insert(key, args.get(2).cloned().unwrap_or_default());
                b"+OK\r\n".to_vec()
            }
            "GET" => match s.strs.get(&arg(1)) {
                Some(v) => bulk(v),
                None => null.to_vec(),
            },
            "DEL" => {
                let k = arg(1);
                let a = s.strs.remove(&k).is_some();
                let b = s.hashes.remove(&k).is_some();
                let c = s.streams.remove(&k).is_some();
                s.ttls.remove(&k);
                integer(i64::from(a || b || c))
            }
            "HSET" => {
                let key = arg(1);
                if s.strs.contains_key(&key) {
                    return WRONG_TYPE.as_bytes().to_vec();
                }
                let h = s.hashes.entry(key).or_default();
                let mut n = 0;
                for kv in args.get(2..).unwrap_or_default().chunks_exact(2) {
                    if let [k, v] = kv {
                        h.push((k.clone(), v.clone()));
                        n += 1;
                    }
                }
                integer(n)
            }
            "HGETALL" => {
                let out: Vec<Vec<u8>> = s
                    .hashes
                    .get(&arg(1))
                    .map(|h| h.iter().flat_map(|(k, v)| [bulk(k), bulk(v)]).collect())
                    .unwrap_or_default();
                arr(&out)
            }
            "PEXPIRE" => {
                let ms: i64 = arg(2).parse().unwrap_or(0);
                s.ttls.insert(arg(1), ms);
                integer(1)
            }
            "PTTL" => integer(s.ttls.get(&arg(1)).copied().unwrap_or(-1)),
            "PING" => b"+PONG\r\n".to_vec(),
            _ => format!("-ERR unknown command '{}'\r\n", arg(0)).into_bytes(),
        }
    }

    /// `XREAD [COUNT n] [BLOCK ms] STREAMS keys... ids...`, a `BLOCK` waiting 50ms at most.
    fn xread(&self, args: &[String], resp3: bool, null: &[u8]) -> Vec<u8> {
        let (mut count, mut block) = (usize::MAX, None::<u64>);
        let mut i = 1;
        while i < args.len() && args[i] != "STREAMS" {
            let n = args.get(i + 1).cloned().unwrap_or_default();
            if args[i] == "COUNT" {
                count = n.parse().unwrap_or(usize::MAX);
            } else {
                block = n.parse().ok();
            }
            i += 2;
        }
        let rest = args.get(i + 1..).unwrap_or_default();
        let (keys, ids) = rest.split_at(rest.len() / 2);
        let deadline = Instant::now() + Duration::from_millis(block.unwrap_or(0).min(50));
        let mut s = self.state();
        loop {
            let mut parts: Vec<Vec<u8>> = Vec::new();
            for (k, key) in keys.iter().enumerate() {
                let (ms, seq) = ids.get(k).and_then(|id| parse_id(id)).unwrap_or((0, 0));
                let got: Vec<Entry> = s
                    .streams
                    .get(key)
                    .map(|st| {
                        st.iter()
                            .filter(|e| e.ms > ms || e.ms == ms && e.seq > seq)
                            .take(count)
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default();
                if !got.is_empty() {
                    if resp3 {
                        let mut p = bulk(key.as_bytes());
                        p.extend(entries(&got));
                        parts.push(p);
                    } else {
                        parts.push(arr(&[bulk(key.as_bytes()), entries(&got)]));
                    }
                }
            }
            if !parts.is_empty() {
                if resp3 {
                    let mut b = format!("%{}\r\n", parts.len()).into_bytes();
                    for p in parts {
                        b.extend(p);
                    }
                    return b;
                }
                return arr(&parts);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if block.is_none() || left.is_zero() {
                return if resp3 {
                    null.to_vec()
                } else {
                    b"*-1\r\n".to_vec()
                };
            }
            s = self
                .0
                .1
                .wait_timeout(s, left)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
    }
}

/// A connection to the fake server.
pub(crate) struct FakeConn {
    srv: Server,
    generation: u64,
    resp3: bool,
    multi: Option<Vec<Vec<Vec<u8>>>>,
    inbuf: Vec<u8>,
    out: Vec<u8>,
    closed: bool,
}

impl FakeConn {
    fn cut(&self) -> bool {
        self.closed || self.srv.state().generation != self.generation
    }

    /// Takes a command from what was sent: its arguments and the bytes it took.
    fn command(buf: &[u8]) -> Option<(Vec<Vec<u8>>, usize)> {
        let line_end = |from: usize| {
            buf.get(from..)?
                .iter()
                .position(|b| *b == b'\n')
                .map(|p| from + p)
        };
        let nl = line_end(0)?;
        let n: usize = String::from_utf8_lossy(buf.get(1..nl.saturating_sub(1))?)
            .parse()
            .ok()?;
        let mut at = nl + 1;
        let mut args = Vec::with_capacity(n);
        for _ in 0..n {
            let nl = line_end(at)?;
            let l: usize = String::from_utf8_lossy(buf.get(at + 1..nl.saturating_sub(1))?)
                .parse()
                .ok()?;
            let start = nl + 1;
            args.push(buf.get(start..start + l)?.to_vec());
            at = start + l + 2;
        }
        Some((args, at))
    }

    fn answer(&mut self, args: &[Vec<u8>]) -> Vec<u8> {
        let name = String::from_utf8_lossy(args.first().map_or(&[][..], Vec::as_slice))
            .to_ascii_uppercase();
        let joined = || {
            args.iter()
                .map(|a| String::from_utf8_lossy(a).into_owned())
                .collect::<Vec<_>>()
                .join(" ")
        };
        match name.as_str() {
            "HELLO" => {
                if self.srv.state().no_hello {
                    b"-ERR unknown command 'HELLO'\r\n".to_vec()
                } else {
                    self.resp3 = args.get(1).is_some_and(|v| v == b"3");
                    b"%1\r\n+proto\r\n:3\r\n".to_vec()
                }
            }
            "CLIENT" | "AUTH" | "SELECT" => b"+OK\r\n".to_vec(),
            "MULTI" => {
                self.multi = Some(Vec::new());
                self.srv.state().cmds.push("MULTI".to_owned());
                b"+OK\r\n".to_vec()
            }
            "EXEC" => {
                self.srv.state().cmds.push("EXEC".to_owned());
                let queued = self.multi.take().unwrap_or_default();
                let out: Vec<Vec<u8>> =
                    queued.iter().map(|q| self.srv.run(q, self.resp3)).collect();
                arr(&out)
            }
            _ => {
                let j = joined();
                self.srv.state().cmds.push(j);
                if let Some(q) = &mut self.multi {
                    q.push(args.to_vec());
                    b"+QUEUED\r\n".to_vec()
                } else {
                    self.srv.run(args, self.resp3)
                }
            }
        }
    }
}

impl Transport for FakeConn {
    fn send(&mut self, b: Vec<u8>) -> Result<(), NetError> {
        if self.cut() {
            return Err(NetError::Broken(
                "the server closed the connection".to_owned(),
            ));
        }
        self.inbuf.extend(b);
        while let Some((args, took)) = Self::command(&self.inbuf) {
            self.inbuf.drain(..took);
            let reply = self.answer(&args);
            self.out.extend(reply);
        }
        Ok(())
    }

    fn read(
        &mut self,
        ctx: &Ctx,
        _deadline: Instant,
        parse: &mut Parse<'_>,
    ) -> Result<Reply, NetError> {
        if ctx.is_done() {
            return Err(NetError::Stopped);
        }
        match parse(&self.out) {
            Ok(Some((v, took))) => {
                self.out.drain(..took.min(self.out.len()));
                Ok(v)
            }
            // The fake answers at once: a reply not all there never will be.
            Ok(None) if self.cut() => Err(NetError::Broken(
                "the server closed the connection".to_owned(),
            )),
            Ok(None) => Err(NetError::Timeout),
            Err(e) => Err(NetError::Broken(e)),
        }
    }

    fn close(&mut self) {
        self.closed = true;
    }
}

impl Server {
    /// Serves the fake on a loopback TCP port as well, for the tests of the real network: each
    /// connection on a thread of its own, its bytes fed to a [`FakeConn`].
    pub(crate) fn serve_tcp(&self) -> std::net::SocketAddr {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let srv = self.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { return };
                let mut c = FakeConn {
                    srv: srv.clone(),
                    generation: srv.state().generation,
                    resp3: false,
                    multi: None,
                    inbuf: Vec::new(),
                    out: Vec::new(),
                    closed: false,
                };
                std::thread::spawn(move || {
                    let mut buf = vec![0u8; 64 << 10];
                    loop {
                        let n = match s.read(&mut buf) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => n,
                        };
                        if c.send(buf[..n].to_vec()).is_err() {
                            return;
                        }
                        let out = std::mem::take(&mut c.out);
                        if s.write_all(&out).is_err() {
                            return;
                        }
                    }
                });
            }
        });
        addr
    }
}

impl Dialer for Server {
    fn dial(&self, _ctx: &Ctx, _deadline: Instant) -> Result<Box<dyn Transport>, NetError> {
        let mut s = self.state();
        if let Some(e) = &s.refuse {
            return Err(NetError::Broken(e.clone()));
        }
        s.dials += 1;
        let generation = s.generation;
        drop(s);
        Ok(Box::new(FakeConn {
            srv: self.clone(),
            generation,
            resp3: false,
            multi: None,
            inbuf: Vec::new(),
            out: Vec::new(),
            closed: false,
        }))
    }
}
