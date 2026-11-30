//! A NATS server in the test's process (fit's `natstest`), on a port of 127.0.0.1: the text
//! protocol (INFO, CONNECT with a token, a user and password, an NKey or a JWT signed with its
//! NKey, PING, PONG, SUB, UNSUB, PUB, HPUB, MSG, HMSG, -ERR), subjects with wildcards and queue
//! groups, and a JetStream of streams in memory with their duplicate windows and durable pull
//! consumers, enough of its API for the client. A hook makes it misbehave. Each connection has a
//! thread.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::missing_panics_doc
)]

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use akio_crypto::base64::URL_SAFE_NO_PAD;
use akio_crypto::ed25519::VerifyingKey;
use akit_config::value::{Value as J, parse};

/// What a hook has the server do with a client's operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum Action {
    Normal,
    /// Ignore it.
    Drop,
    /// Close the connection.
    Close,
    /// Answer `-ERR 'fatal'`, and close.
    Fatal,
    /// Answer `-ERR 'Permissions Violation ...'`, and go on.
    Deny,
    /// Stop answering anything on the connection.
    Silence,
}

/// A server's options.
#[derive(Debug, Clone, Default)]
pub(crate) struct Options {
    pub(crate) token: String,
    pub(crate) user: String,
    pub(crate) pass: String,
    /// A user's public key (`U...`) that may connect, signing the nonce.
    pub(crate) nkey: String,
    /// JWTs taken from any key, their `sub` claim the key.
    pub(crate) jwt: bool,
    pub(crate) max_payload: usize,
    pub(crate) connect_urls: Vec<String>,
}

const NONCE: &str = "fake-nonce";

type Hook = Arc<dyn Fn(&str, &str) -> Action + Send + Sync>;

struct Conn {
    w: Mutex<TcpStream>,
    subs: Mutex<BTreeMap<String, (String, String)>>,
    silent: Mutex<bool>,
}

impl Conn {
    fn send(&self, b: &[u8]) {
        if !*self.silent.lock().unwrap() {
            let _ = self.w.lock().unwrap().write_all(b);
        }
    }
}

/// A message a stream holds.
#[derive(Debug, Clone)]
pub(crate) struct StoredMsg {
    pub(crate) seq: u64,
    pub(crate) subject: String,
    pub(crate) header: Vec<u8>,
    pub(crate) data: Vec<u8>,
    pub(crate) time_ns: i64,
}

struct Pull {
    id: u64,
    reply: String,
    left: usize,
}

struct Consumer {
    cfg: String,
    ack_policy: String,
    filters: Vec<String>,
    /// The next stream sequence to deliver.
    next: u64,
    dseq: u64,
    /// Delivered, not acknowledged.
    pending: HashMap<u64, Instant>,
    ack_wait: Duration,
    acked: u64,
    waiting: Vec<Pull>,
}

impl Consumer {
    fn matches(&self, subject: &str) -> bool {
        self.filters.is_empty() || self.filters.iter().any(|f| matches(f, subject))
    }
}

struct Stream {
    name: String,
    subjects: Vec<String>,
    msgs: Vec<StoredMsg>,
    ids: HashMap<String, u64>,
    consumers: HashMap<String, Consumer>,
}

#[derive(Default)]
struct State {
    conns: Vec<Arc<Conn>>,
    streams: HashMap<String, Stream>,
    hook: Option<Hook>,
    next_pull: u64,
    closed: bool,
}

/// The fake server.
#[derive(Clone)]
pub(crate) struct Server {
    opts: Arc<Options>,
    st: Arc<Mutex<State>>,
    addr: String,
}

/// Whether `subject` matches `pattern`, with `*` for a token and `>` for the rest.
pub(crate) fn matches(pattern: &str, subject: &str) -> bool {
    let p: Vec<&str> = pattern.split('.').collect();
    let t: Vec<&str> = subject.split('.').collect();
    for (i, x) in p.iter().enumerate() {
        if *x == ">" {
            return t.len() > i;
        }
        if i >= t.len() || (*x != "*" && *x != t[i]) {
            return false;
        }
    }
    p.len() == t.len()
}

fn get<'a>(o: &'a [(String, J)], k: &str) -> Option<&'a J> {
    o.iter().find(|(n, _)| n == k).map(|(_, v)| v)
}

fn s_of(o: &[(String, J)], k: &str) -> String {
    match get(o, k) {
        Some(J::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn n_of(o: &[(String, J)], k: &str) -> i64 {
    match get(o, k) {
        Some(J::Number(n)) => n.parse::<f64>().map_or(0, |f| f as i64),
        _ => 0,
    }
}

fn obj_of(s: &[u8]) -> Vec<(String, J)> {
    match parse(&String::from_utf8_lossy(s)) {
        Ok(J::Object(m)) => m,
        _ => Vec::new(),
    }
}

fn quote(s: &str) -> String {
    let mut b = String::new();
    akit_sync::json::append_string(&mut b, s);
    b
}

/// An NKey's public key bytes.
fn nkey_public(public: &str) -> Option<[u8; 32]> {
    const B32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in public.bytes() {
        let v = B32.iter().position(|&x| x == c)? as u32;
        acc = ((acc << 5) | v) & 0xffff;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xff) as u8);
        }
    }
    if out.len() != 35 {
        return None;
    }
    let mut k = [0u8; 32];
    k.copy_from_slice(&out[1..33]);
    Some(k)
}

fn verify(public: &str, sig: &str) -> bool {
    let (Some(k), Ok(s)) = (nkey_public(public), URL_SAFE_NO_PAD.decode(sig)) else {
        return false;
    };
    VerifyingKey::from_bytes(&k).is_ok_and(|vk| vk.verify(NONCE.as_bytes(), &s).is_ok())
}

impl Server {
    /// A server on a loopback port.
    pub(crate) fn start(mut opts: Options) -> Server {
        if opts.max_payload == 0 {
            opts.max_payload = 1 << 20;
        }
        let ln = TcpListener::bind("127.0.0.1:0").unwrap();
        let s = Server {
            opts: Arc::new(opts),
            st: Arc::default(),
            addr: ln.local_addr().unwrap().to_string(),
        };
        let s2 = s.clone();
        std::thread::spawn(move || {
            for c in ln.incoming() {
                let Ok(c) = c else { return };
                if s2.st.lock().unwrap().closed {
                    return;
                }
                let s3 = s2.clone();
                std::thread::spawn(move || s3.serve(c));
            }
        });
        s
    }

    pub(crate) fn addr(&self) -> String {
        self.addr.clone()
    }

    /// Closes every client's connection.
    pub(crate) fn kick(&self) {
        for c in &self.st.lock().unwrap().conns {
            let _ = c.w.lock().unwrap().shutdown(Shutdown::Both);
        }
    }

    /// Stops the server.
    pub(crate) fn close(&self) {
        self.st.lock().unwrap().closed = true;
        self.kick();
        let _ = TcpStream::connect(&self.addr);
    }

    /// How many clients are connected.
    pub(crate) fn conns(&self) -> usize {
        self.st.lock().unwrap().conns.len()
    }

    /// How many subscriptions `subject` matches.
    pub(crate) fn subscribed(&self, subject: &str) -> usize {
        self.st
            .lock()
            .unwrap()
            .conns
            .iter()
            .map(|c| {
                c.subs
                    .lock()
                    .unwrap()
                    .values()
                    .filter(|(p, _)| matches(p, subject))
                    .count()
            })
            .sum()
    }

    /// Sends every client an INFO line.
    pub(crate) fn send_info(&self, info: &str) {
        let line = format!("INFO {info}\r\n");
        for c in &self.st.lock().unwrap().conns {
            c.send(line.as_bytes());
        }
    }

    /// Has `hook` asked about each operation a client sends: PUB, HPUB, SUB, UNSUB, PING or
    /// CONNECT, and its subject.
    pub(crate) fn set_hook(&self, hook: Option<Hook>) {
        self.st.lock().unwrap().hook = hook;
    }

    fn hook(&self, op: &str, subject: &str) -> Action {
        let h = self.st.lock().unwrap().hook.clone();
        h.map_or(Action::Normal, |h| h(op, subject))
    }

    fn serve(&self, nc: TcpStream) {
        let o = &self.opts;
        let auth = !o.token.is_empty() || !o.user.is_empty() || !o.nkey.is_empty() || o.jwt;
        let mut info = format!(
            r#"{{"server_id":"FAKE","version":"2.11.0","headers":true,"max_payload":{},"jetstream":true,"auth_required":{auth},"tls_required":false"#,
            o.max_payload
        );
        if !o.connect_urls.is_empty() {
            info.push_str(&format!(
                r#","connect_urls":[{}]"#,
                o.connect_urls
                    .iter()
                    .map(|u| quote(u))
                    .collect::<Vec<_>>()
                    .join(",")
            ));
        }
        if !o.nkey.is_empty() || o.jwt {
            info.push_str(&format!(r#","nonce":"{NONCE}""#));
        }
        info.push('}');
        let mut w = nc.try_clone().unwrap();
        if w.write_all(format!("INFO {info}\r\n").as_bytes()).is_err() {
            return;
        }
        let mut br = BufReader::new(nc.try_clone().unwrap());
        let mut line = String::new();
        if br.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let line = line.trim_end().to_owned();
        let (op, arg) = line.split_once(' ').unwrap_or((&line, ""));
        if op != "CONNECT" || self.hook("CONNECT", "") == Action::Fatal || !self.auth(arg) {
            let _ = w.write_all(b"-ERR 'Authorization Violation'\r\n");
            return;
        }
        let c = Arc::new(Conn {
            w: Mutex::new(nc),
            subs: Mutex::default(),
            silent: Mutex::new(false),
        });
        {
            let mut st = self.st.lock().unwrap();
            if st.closed {
                return;
            }
            st.conns.push(Arc::clone(&c));
        }
        self.read_loop(&c, &mut br);
        self.st
            .lock()
            .unwrap()
            .conns
            .retain(|x| !Arc::ptr_eq(x, &c));
        let _ = c.w.lock().unwrap().shutdown(Shutdown::Both);
    }

    fn read_loop(&self, c: &Arc<Conn>, br: &mut BufReader<TcpStream>) {
        loop {
            let mut line = String::new();
            if br.read_line(&mut line).unwrap_or(0) == 0 {
                return;
            }
            let line = line.trim_end().to_owned();
            let (op, arg) = line.split_once(' ').unwrap_or((&line, ""));
            let mut f: Vec<String> = arg.split_whitespace().map(str::to_owned).collect();
            let subject = f.first().cloned().unwrap_or_default();
            let (mut hdr, mut data) = (Vec::new(), Vec::new());
            if op == "PUB" || op == "HPUB" {
                let n: usize = f.last().and_then(|x| x.parse().ok()).unwrap_or(0);
                if n > self.opts.max_payload {
                    c.send(b"-ERR 'Maximum Payload Violation'\r\n");
                    return;
                }
                let mut buf = vec![0u8; n + 2];
                if br.read_exact(&mut buf).is_err() {
                    return;
                }
                buf.truncate(n);
                data = buf;
                if op == "HPUB" {
                    let h: usize = f[f.len() - 2].parse().unwrap_or(0);
                    hdr = data[..h].to_vec();
                    data = data[h..].to_vec();
                    f.pop();
                }
                f.pop();
            }
            match self.hook(op, &subject) {
                Action::Drop => continue,
                Action::Close => return,
                Action::Fatal => {
                    c.send(b"-ERR 'fatal'\r\n");
                    return;
                }
                Action::Deny => {
                    c.send(
                        format!("-ERR 'Permissions Violation for Publish to {subject}'\r\n")
                            .as_bytes(),
                    );
                    continue;
                }
                Action::Silence => *c.silent.lock().unwrap() = true,
                Action::Normal => {}
            }
            match op {
                "PING" => c.send(b"PONG\r\n"),
                "SUB" => {
                    let sid = f.last().cloned().unwrap_or_default();
                    let queue = if f.len() == 3 {
                        f[1].clone()
                    } else {
                        String::new()
                    };
                    c.subs.lock().unwrap().insert(sid, (f[0].clone(), queue));
                }
                "UNSUB" => {
                    c.subs.lock().unwrap().remove(&f[0]);
                }
                "PUB" | "HPUB" => {
                    let reply = if f.len() == 2 {
                        f[1].clone()
                    } else {
                        String::new()
                    };
                    self.publish(&f[0], &reply, &hdr, &data);
                }
                _ => {}
            }
        }
    }

    fn auth(&self, arg: &str) -> bool {
        let c = obj_of(arg.as_bytes());
        let o = &self.opts;
        if !o.token.is_empty() {
            return s_of(&c, "auth_token") == o.token;
        }
        if !o.user.is_empty() {
            return s_of(&c, "user") == o.user && s_of(&c, "pass") == o.pass;
        }
        if !o.nkey.is_empty() {
            return s_of(&c, "nkey") == o.nkey && verify(&o.nkey, &s_of(&c, "sig"));
        }
        if o.jwt {
            let jwt = s_of(&c, "jwt");
            let parts: Vec<&str> = jwt.split('.').collect();
            if parts.len() != 3 {
                return false;
            }
            let Ok(claims) = URL_SAFE_NO_PAD.decode(parts[1]) else {
                return false;
            };
            let sub = s_of(&obj_of(&claims), "sub");
            return verify(&sub, &s_of(&c, "sig"));
        }
        true
    }

    /// Routes a message: to JetStream's API, an acknowledgement, a stream, and the
    /// subscriptions that match.
    fn publish(&self, subject: &str, reply: &str, hdr: &[u8], data: &[u8]) {
        if let Some(op) = subject.strip_prefix("$JS.API.") {
            self.api(op, reply, data);
            return;
        }
        if subject.starts_with("$JS.ACK.") {
            self.ack(subject);
            if !reply.is_empty() {
                self.deliver(reply, "", &[], &[]);
            }
            return;
        }
        let stream = self.stream_of(subject);
        if let Some(name) = &stream {
            let ack = self.store(name, subject, hdr, data);
            if !reply.is_empty() {
                self.deliver(reply, "", &[], ack.as_bytes());
            }
        }
        if self.deliver(subject, reply, hdr, data) == 0 && stream.is_none() && !reply.is_empty() {
            self.status(reply, 503, "");
        }
    }

    /// Sends a message to the subscriptions `subject` matches, one of each queue group, and
    /// returns how many it went to.
    pub(crate) fn deliver(&self, subject: &str, reply: &str, hdr: &[u8], data: &[u8]) -> usize {
        self.deliver_as(subject, subject, reply, hdr, data)
    }

    fn deliver_as(&self, to: &str, subject: &str, reply: &str, hdr: &[u8], data: &[u8]) -> usize {
        let mut outs: Vec<(Arc<Conn>, String)> = Vec::new();
        {
            let st = self.st.lock().unwrap();
            let mut queues: Vec<String> = Vec::new();
            for c in &st.conns {
                for (sid, (pat, q)) in c.subs.lock().unwrap().iter() {
                    if matches(pat, to) && (q.is_empty() || !queues.contains(q)) {
                        if !q.is_empty() {
                            queues.push(q.clone());
                        }
                        outs.push((Arc::clone(c), sid.clone()));
                    }
                }
            }
        }
        let r = if reply.is_empty() {
            String::new()
        } else {
            format!(" {reply}")
        };
        for (c, sid) in &outs {
            let mut b = if hdr.is_empty() {
                format!("MSG {subject} {sid}{r} {}\r\n", data.len()).into_bytes()
            } else {
                let mut b = format!(
                    "HMSG {subject} {sid}{r} {} {}\r\n",
                    hdr.len(),
                    hdr.len() + data.len()
                )
                .into_bytes();
                b.extend_from_slice(hdr);
                b
            };
            b.extend_from_slice(data);
            b.extend_from_slice(b"\r\n");
            c.send(&b);
        }
        outs.len()
    }

    fn status(&self, to: &str, code: u16, desc: &str) {
        self.deliver(
            to,
            "",
            format!("NATS/1.0 {code} {desc}\r\n\r\n").as_bytes(),
            &[],
        );
    }

    /// Makes a stream of `subjects`.
    pub(crate) fn add_stream(&self, name: &str, subjects: &[&str]) {
        self.st.lock().unwrap().streams.insert(
            name.to_owned(),
            Stream {
                name: name.to_owned(),
                subjects: subjects.iter().map(|s| (*s).to_owned()).collect(),
                msgs: Vec::new(),
                ids: HashMap::new(),
                consumers: HashMap::new(),
            },
        );
    }

    /// A stream's messages.
    pub(crate) fn messages(&self, stream: &str) -> Vec<StoredMsg> {
        self.st
            .lock()
            .unwrap()
            .streams
            .get(stream)
            .map(|s| s.msgs.clone())
            .unwrap_or_default()
    }

    /// How many messages a consumer has delivered and not had acknowledged, and its
    /// acknowledgement floor; `None` for no consumer.
    pub(crate) fn pending(&self, stream: &str, name: &str) -> Option<(usize, u64)> {
        let st = self.st.lock().unwrap();
        let c = st.streams.get(stream)?.consumers.get(name)?;
        Some((c.pending.len(), c.acked))
    }

    /// Deletes a consumer, answering its waiting pulls 409.
    pub(crate) fn remove_consumer(&self, stream: &str, name: &str) {
        self.end(stream, name, true, "Consumer Deleted");
    }

    /// Answers a consumer's waiting pulls 409 as a leader's move does, the consumer kept, and
    /// returns how many there were.
    pub(crate) fn move_leader(&self, stream: &str, name: &str) -> usize {
        self.end(stream, name, false, "Leadership Change")
    }

    fn end(&self, stream: &str, name: &str, remove: bool, why: &str) -> usize {
        let waiting = {
            let mut st = self.st.lock().unwrap();
            let Some(s) = st.streams.get_mut(stream) else {
                return 0;
            };
            let w = s
                .consumers
                .get_mut(name)
                .map(|c| std::mem::take(&mut c.waiting))
                .unwrap_or_default();
            if remove {
                s.consumers.remove(name);
            }
            w
        };
        for p in &waiting {
            self.status(&p.reply, 409, why);
        }
        waiting.len()
    }

    fn stream_of(&self, subject: &str) -> Option<String> {
        let st = self.st.lock().unwrap();
        st.streams
            .values()
            .find(|s| s.subjects.iter().any(|p| matches(p, subject)))
            .map(|s| s.name.clone())
    }

    /// Keeps a message, unless its Nats-Msg-Id was seen, and serves the waiting pulls; it
    /// returns the PubAck.
    fn store(&self, name: &str, subject: &str, hdr: &[u8], data: &[u8]) -> String {
        let id = String::from_utf8_lossy(hdr)
            .split("\r\n")
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.trim().eq_ignore_ascii_case("Nats-Msg-Id"))
            .map(|(_, v)| v.trim().to_owned())
            .unwrap_or_default();
        let names: Vec<String>;
        let ack;
        {
            let mut st = self.st.lock().unwrap();
            let s = st.streams.get_mut(name).unwrap();
            if !id.is_empty()
                && let Some(seq) = s.ids.get(&id)
            {
                return format!(
                    r#"{{"stream":{},"seq":{seq},"duplicate":true}}"#,
                    quote(name)
                );
            }
            let seq = s.msgs.len() as u64 + 1;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos() as i64;
            s.msgs.push(StoredMsg {
                seq,
                subject: subject.to_owned(),
                header: hdr.to_vec(),
                data: data.to_vec(),
                time_ns: now,
            });
            if !id.is_empty() {
                s.ids.insert(id, seq);
            }
            names = s.consumers.keys().cloned().collect();
            ack = format!(r#"{{"stream":{},"seq":{seq}}}"#, quote(name));
        }
        for n in names {
            self.serve_waiting(name, &n);
        }
        ack
    }

    /// Answers a JetStream API request.
    fn api(&self, op: &str, reply: &str, data: &[u8]) {
        let answer = |v: &str| {
            self.deliver(reply, "", &[], v.as_bytes());
        };
        let api_err = |code: u16, err: u32, desc: &str| {
            answer(&format!(
                r#"{{"error":{{"code":{code},"err_code":{err},"description":{}}}}}"#,
                quote(desc)
            ));
        };
        let t: Vec<&str> = op.split('.').collect();
        let sname = if t.len() == 5 && t[0] == "CONSUMER" && t[1] == "MSG" {
            t[3]
        } else {
            t.get(2).copied().unwrap_or("")
        };
        if t.len() == 3 && t[0] == "STREAM" && t[1] == "CREATE" {
            let cfg = obj_of(data);
            let subjects: Vec<String> = match get(&cfg, "subjects") {
                Some(J::Array(a)) => a
                    .iter()
                    .filter_map(|x| match x {
                        J::String(s) => Some(s.clone()),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            };
            let subs: Vec<&str> = subjects.iter().map(String::as_str).collect();
            self.add_stream(t[2], &subs);
            answer(&self.stream_info(t[2]));
            return;
        }
        if !self.st.lock().unwrap().streams.contains_key(sname) {
            api_err(404, 10059, "stream not found");
            return;
        }
        match (t.len(), t[0], t.get(1).copied().unwrap_or("")) {
            (3, "STREAM", "INFO") => answer(&self.stream_info(sname)),
            (4, "CONSUMER", "CREATE") => {
                let req = obj_of(data);
                let cfg = match get(&req, "config") {
                    Some(J::Object(m)) => m.clone(),
                    _ => Vec::new(),
                };
                let raw = String::from_utf8_lossy(data).into_owned();
                answer(&self.create_consumer(sname, t[3], &cfg, &raw));
            }
            (4, "CONSUMER", "INFO" | "DELETE") => {
                let found = self.st.lock().unwrap().streams[sname]
                    .consumers
                    .contains_key(t[3]);
                if !found {
                    api_err(404, 10014, "consumer not found");
                } else if t[1] == "DELETE" {
                    self.remove_consumer(sname, t[3]);
                    answer(r#"{"success":true}"#);
                } else {
                    answer(&self.consumer_info(sname, t[3]));
                }
            }
            (5, "CONSUMER", "MSG") if t[2] == "NEXT" => self.next(sname, t[4], reply, data),
            _ => api_err(400, 10003, "bad request"),
        }
    }

    fn next(&self, sname: &str, cname: &str, reply: &str, data: &[u8]) {
        let req = obj_of(data);
        let batch = n_of(&req, "batch").max(1) as usize;
        let expires = n_of(&req, "expires");
        let no_wait = matches!(get(&req, "no_wait"), Some(J::Bool(true)));
        let id;
        {
            let mut st = self.st.lock().unwrap();
            st.next_pull += 1;
            id = st.next_pull;
            let Some(c) = st
                .streams
                .get_mut(sname)
                .and_then(|s| s.consumers.get_mut(cname))
            else {
                drop(st);
                // As an old server answers.
                self.status(reply, 404, "No Messages");
                return;
            };
            c.waiting.push(Pull {
                id,
                reply: reply.to_owned(),
                left: batch,
            });
        }
        self.serve_waiting(sname, cname);
        let still = {
            let mut st = self.st.lock().unwrap();
            let Some(c) = st
                .streams
                .get_mut(sname)
                .and_then(|s| s.consumers.get_mut(cname))
            else {
                return;
            };
            let still = c.waiting.iter().any(|p| p.id == id);
            if still && no_wait {
                c.waiting.retain(|p| p.id != id);
            }
            still
        };
        if still && no_wait {
            self.status(reply, 404, "No Messages");
        } else if still {
            let s = self.clone();
            let (sname, cname, reply) = (sname.to_owned(), cname.to_owned(), reply.to_owned());
            let wait = Duration::from_nanos(expires.max(1_000_000) as u64);
            std::thread::spawn(move || {
                std::thread::sleep(wait);
                let found = {
                    let mut st = s.st.lock().unwrap();
                    st.streams
                        .get_mut(&sname)
                        .and_then(|x| x.consumers.get_mut(&cname))
                        .is_some_and(|c| {
                            let had = c.waiting.iter().any(|p| p.id == id);
                            c.waiting.retain(|p| p.id != id);
                            had
                        })
                };
                if found {
                    s.status(&reply, 408, "Request Timeout");
                }
            });
        }
    }

    fn stream_info(&self, name: &str) -> String {
        let st = self.st.lock().unwrap();
        let s = &st.streams[name];
        let (first, last) = match (s.msgs.first(), s.msgs.last()) {
            (Some(f), Some(l)) => (f.seq, l.seq),
            _ => (0, 0),
        };
        format!(
            r#"{{"config":{{"name":{},"subjects":[{}]}},"state":{{"messages":{},"first_seq":{first},"last_seq":{last}}}}}"#,
            quote(&s.name),
            s.subjects
                .iter()
                .map(|x| quote(x))
                .collect::<Vec<_>>()
                .join(","),
            s.msgs.len()
        )
    }

    fn create_consumer(&self, sname: &str, name: &str, cfg: &[(String, J)], raw: &str) -> String {
        {
            let mut st = self.st.lock().unwrap();
            let s = st.streams.get_mut(sname).unwrap();
            if !s.consumers.contains_key(name) {
                let mut filters = Vec::new();
                let f = s_of(cfg, "filter_subject");
                if !f.is_empty() {
                    filters.push(f);
                }
                if let Some(J::Array(a)) = get(cfg, "filter_subjects") {
                    for x in a {
                        if let J::String(x) = x {
                            filters.push(x.clone());
                        }
                    }
                }
                let wait = n_of(cfg, "ack_wait");
                let next = match s_of(cfg, "deliver_policy").as_str() {
                    "new" => s.msgs.len() as u64 + 1,
                    "by_start_sequence" => n_of(cfg, "opt_start_seq") as u64,
                    _ => 1,
                };
                let cfg_json = obj_section(raw, "config");
                s.consumers.insert(
                    name.to_owned(),
                    Consumer {
                        cfg: cfg_json,
                        ack_policy: s_of(cfg, "ack_policy"),
                        filters,
                        next,
                        dseq: 0,
                        pending: HashMap::new(),
                        ack_wait: if wait > 0 {
                            Duration::from_nanos(wait as u64)
                        } else {
                            Duration::from_secs(30)
                        },
                        acked: next.saturating_sub(1),
                        waiting: Vec::new(),
                    },
                );
            }
        }
        self.consumer_info(sname, name)
    }

    fn consumer_info(&self, sname: &str, name: &str) -> String {
        let st = self.st.lock().unwrap();
        let s = &st.streams[sname];
        let c = &s.consumers[name];
        let left = s
            .msgs
            .iter()
            .filter(|m| m.seq >= c.next && c.matches(&m.subject))
            .count();
        format!(
            r#"{{"stream_name":{},"name":{},"config":{},"num_pending":{left},"num_ack_pending":{},"ack_floor":{{"stream_seq":{}}},"delivered":{{"stream_seq":{},"consumer_seq":{}}}}}"#,
            quote(sname),
            quote(name),
            c.cfg,
            c.pending.len(),
            c.acked,
            c.next.saturating_sub(1),
            c.dseq
        )
    }

    /// Hands a consumer's waiting pulls what it has to deliver: messages whose acknowledgement
    /// wait passed first, then new ones.
    fn serve_waiting(&self, sname: &str, cname: &str) {
        let mut outs: Vec<(String, StoredMsg, String)> = Vec::new();
        {
            let mut st = self.st.lock().unwrap();
            let Some(s) = st.streams.get_mut(sname) else {
                return;
            };
            let msgs = s.msgs.clone();
            let Some(c) = s.consumers.get_mut(cname) else {
                return;
            };
            while !c.waiting.is_empty() {
                let mut m: Option<StoredMsg> = None;
                let mut late: Vec<u64> = c
                    .pending
                    .iter()
                    .filter(|(_, at)| at.elapsed() >= c.ack_wait)
                    .map(|(s, _)| *s)
                    .collect();
                late.sort_unstable();
                if let Some(seq) = late.first() {
                    m = Some(msgs[(*seq - 1) as usize].clone());
                }
                while m.is_none() && c.next <= msgs.len() as u64 {
                    let cand = &msgs[(c.next - 1) as usize];
                    if c.matches(&cand.subject) {
                        m = Some(cand.clone());
                    }
                    c.next += 1;
                }
                let Some(m) = m else { break };
                c.dseq += 1;
                if c.ack_policy != "none" {
                    c.pending.insert(m.seq, Instant::now());
                }
                let ack = format!(
                    "$JS.ACK.{sname}.{cname}.1.{}.{}.{}.0",
                    m.seq, c.dseq, m.time_ns
                );
                let p = &mut c.waiting[0];
                outs.push((p.reply.clone(), m, ack));
                p.left -= 1;
                if p.left == 0 {
                    c.waiting.remove(0);
                }
            }
        }
        for (to, m, ack) in outs {
            self.deliver_as(&to, &m.subject, &ack, &m.header, &m.data);
        }
    }

    /// Takes a `$JS.ACK` subject's acknowledgement.
    fn ack(&self, subject: &str) {
        let t: Vec<&str> = subject.split('.').collect();
        if t.len() != 9 {
            return;
        }
        let seq: u64 = t[5].parse().unwrap_or(0);
        let mut st = self.st.lock().unwrap();
        let Some(c) = st
            .streams
            .get_mut(t[2])
            .and_then(|s| s.consumers.get_mut(t[3]))
        else {
            return;
        };
        let all = c.ack_policy == "all";
        c.pending.retain(|p, _| !(*p == seq || (all && *p < seq)));
        c.acked = c.next.saturating_sub(1);
        for p in c.pending.keys() {
            c.acked = c.acked.min(p - 1);
        }
    }
}

/// The JSON of member `k` of the object `raw`, as it was written (`{}` when it is not there).
fn obj_section(raw: &str, k: &str) -> String {
    let key = format!("\"{k}\":");
    let Some(i) = raw.find(&key) else {
        return "{}".to_owned();
    };
    let rest = &raw[i + key.len()..];
    let mut depth = 0;
    let mut in_str = false;
    let mut esc = false;
    for (j, ch) in rest.char_indices() {
        if in_str {
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return rest[..=j].to_owned();
                }
            }
            _ => {}
        }
    }
    "{}".to_owned()
}

/// Waits until `cond` holds, failing the test after five seconds.
pub(crate) fn eventually(what: &str, mut cond: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(5);
    while !cond() {
        assert!(Instant::now() < until, "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}
