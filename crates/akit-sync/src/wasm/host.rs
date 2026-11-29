//! The sync ABI's host functions (fit's `plugin/wasm/sync.go`), as functions of akio-wasm's
//! [`Linker`], and the call they serve.
//!
//! A host function given what the ABI does not allow fails the call (a trap whose message says
//! what): a buffer outside the plugin's memory, an index out of range or going back, more than
//! `max_output_bytes` handed back, a checkpoint that is not JSON or longer than 64 KiB, an HTTP
//! request that is not one, or to a host `allow_hosts` does not name, HTTP or `sleep` from a
//! transform's or a codec's plugin, and any of them called outside a call.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use akio_http::Headers;
use akio_http::client::{CancelToken, Client, ClientRequest};
use akio_wasm::{Caller, LinkError, Linker, Trap, TypedFunc};
use akit_observe::logger::{Level, Logger};

use super::{HOST_MODULE, MAX_CHECKPOINT, MAX_FIELD, MAX_LOGS, SYNC_MODULE};
use crate::binary::{BinaryBatch, BinaryReader};
use crate::json;
use crate::record::Record;

/// `request_get`'s field that is the plugin's config.
const FIELD_CONFIG: u32 = 5;

/// The longest HTTP request a connector's plugin may describe (its JSON, its body included):
/// 16 MiB (rule 11; fit reads what the plugin's memory holds).
pub(crate) const MAX_REQUEST: u32 = 16 << 20;

/// How often a host function that waits (an HTTP response, `sleep`) looks whether its call was
/// stopped: the pipeline stopping, the pool closing.
const WAKE: Duration = Duration::from_millis(50);

/// What a pool's instances share: the plugin's settings, its HTTP client, the form its first
/// instance took, and the bound on its log lines.
#[derive(Debug)]
pub(crate) struct Shared {
    /// `path`, naming the plugin in its log lines.
    pub(crate) path: String,
    /// `config`, which `request_get(5)` gives.
    pub(crate) config: String,
    /// The export the pool calls.
    pub(crate) export: &'static str,
    /// How long a call may run.
    pub(crate) timeout: Duration,
    /// The most bytes a call may hand back.
    pub(crate) max_output: u64,
    /// The hosts a connector may reach; `None` for a plugin that may reach none, nor sleep.
    pub(crate) allow: Option<Vec<String>>,
    /// The HTTP client of a connector run with an engine.
    pub(crate) client: Option<Client>,
    /// The form offered to the plugin.
    pub(crate) offer: AtomicU32,
    /// The form the first instance took, which every instance must take ([`FORM_UNSET`] before).
    pub(crate) form: AtomicU32,
    logs: Mutex<(u64, u32)>,
    started: Instant,
}

/// [`Shared::form`] before an instance took one.
pub(crate) const FORM_UNSET: u32 = u32::MAX;

impl Shared {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        path: &str,
        config: &str,
        export: &'static str,
        timeout: Duration,
        max_output: u64,
        allow: Option<Vec<String>>,
        client: Option<Client>,
        offer: u32,
    ) -> Shared {
        Shared {
            path: path.to_owned(),
            config: config.to_owned(),
            export,
            timeout,
            max_output,
            allow,
            client,
            offer: AtomicU32::new(offer),
            form: AtomicU32::new(FORM_UNSET),
            logs: Mutex::new((0, 0)),
            started: Instant::now(),
        }
    }

    /// Whether another line may be written this second: at most [`MAX_LOGS`].
    pub(crate) fn may_log(&self) -> bool {
        let second = self.started.elapsed().as_secs();
        let mut l = self.logs.lock().unwrap_or_else(PoisonError::into_inner);
        if l.0 != second {
            *l = (second, 0);
        }
        l.1 = l.1.saturating_add(1);
        l.1 <= MAX_LOGS
    }

    /// The lines counted this second, for the tests.
    #[cfg(test)]
    pub(crate) fn logs(&self) -> (u64, u32) {
        *self.logs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sets the lines counted this second, for the tests.
    #[cfg(test)]
    pub(crate) fn set_logs(&self, n: u32) {
        *self.logs.lock().unwrap_or_else(PoisonError::into_inner) =
            (self.started.elapsed().as_secs(), n);
    }
}

/// One call of a sync plugin, as its host functions see and fill it.
#[derive(Debug, Default)]
pub(crate) struct Call {
    /// The input: the batch, the bytes to decode, or the checkpoint.
    pub(crate) input: Vec<u8>,
    /// The batch in the binary form, which `input` is then, for `records_emit` to take parts
    /// of its records from.
    pub(crate) batch: Option<BinaryBatch>,
    /// How many records the input holds, which `record_emit` and `fail` may name.
    pub(crate) n: usize,
    /// The index named last.
    last: usize,
    /// The records the plugin handed back, with the input's record each comes from.
    pub(crate) outs: Vec<(usize, Record)>,
    /// The records it failed.
    pub(crate) fails: Vec<(usize, String)>,
    /// Why the call failed, as it said (`fail(-1)`).
    pub(crate) fail_msg: Option<String>,
    /// What `output` appended.
    pub(crate) output: Vec<u8>,
    /// What it handed back, counted against `max_output_bytes`.
    bytes: u64,
    /// The checkpoint a poll moved to.
    pub(crate) checkpoint: Option<String>,
    /// The last HTTP request's outcome: its status (0 for none), fields and body, or its error.
    pub(crate) status: u16,
    headers: Headers,
    body: Vec<u8>,
    pub(crate) http_err: Option<String>,
    /// Raised when whoever waits for the call stops waiting: a host function that waits returns.
    pub(crate) stop: Arc<AtomicBool>,
}

impl Call {
    /// A call of `n` records over `input`.
    pub(crate) fn new(input: Vec<u8>, n: usize) -> Call {
        Call {
            input,
            n,
            ..Call::default()
        }
    }

    /// Why the call that returned `status` failed.
    pub(crate) fn failure(&self, status: u32) -> String {
        match &self.fail_msg {
            Some(m) if !m.is_empty() => m.clone(),
            _ => format!("the plugin returned {status}"),
        }
    }

    /// Checks `i` is an index a record may be emitted for, and no earlier than the last.
    fn index(&mut self, f: &str, i: i64) -> Result<usize, Trap> {
        let n = self.n;
        let at = usize::try_from(i)
            .ok()
            .filter(|i| *i < n)
            .ok_or_else(|| abi(&format!("{f} names record {i} of {n}")))?;
        if at < self.last {
            return Err(abi(&format!("{f} went back, to record {at}")));
        }
        self.last = at;
        Ok(at)
    }
}

/// The state of an instance's store: what the pool shares, the export it calls, and the call
/// it runs.
#[derive(Debug)]
pub(crate) struct Host {
    pub(crate) shared: Arc<Shared>,
    pub(crate) export: Option<TypedFunc<(u32,), u32>>,
    pub(crate) call: Option<Call>,
}

impl Host {
    pub(crate) fn new(shared: Arc<Shared>) -> Host {
        Host {
            shared,
            export: None,
            call: None,
        }
    }
}

/// How a host function fails the call that made it.
pub(crate) fn abi(msg: &str) -> Trap {
    Trap::Host(msg.into())
}

type C<'a, 'b> = &'a mut Caller<'b, Host>;

/// The call the instance running a host function serves.
fn call_of<'a>(c: &'a mut Caller<'_, Host>) -> Result<&'a mut Call, Trap> {
    c.state_mut()
        .call
        .as_mut()
        .ok_or_else(|| abi("a sync host function called outside a sync call"))
}

/// The call of a connector plugin, which may reach the outside; any other's fails.
fn connector<'a>(c: &'a mut Caller<'_, Host>, what: &str) -> Result<&'a mut Call, Trap> {
    if c.state().shared.allow.is_none() {
        call_of(c)?;
        return Err(abi(&format!(
            "only a source's or a sink's plugin may {what}"
        )));
    }
    call_of(c)
}

/// `n` bytes of the plugin's memory at `ptr`, copied, at most `max`.
fn read(c: &Caller<'_, Host>, ptr: u32, n: u32, max: u32, what: &str) -> Result<Vec<u8>, Trap> {
    if n > max {
        return Err(abi(what));
    }
    c.read(ptr, n)
        .map(<[u8]>::to_vec)
        .map_err(|_| abi("a string outside the plugin's memory"))
}

/// A message, log line or field name, as text.
fn field(c: &Caller<'_, Host>, ptr: u32, n: u32) -> Result<String, Trap> {
    let b = read(c, ptr, n, MAX_FIELD, "a field longer than 64 KiB")?;
    Ok(String::from_utf8_lossy(&b).into_owned())
}

/// `n` bytes of the plugin's memory at `ptr`, counted against what a call may hand back.
fn take(c: &mut Caller<'_, Host>, ptr: u32, n: u32) -> Result<Vec<u8>, Trap> {
    let max = c.state().shared.max_output;
    let call = call_of(c)?;
    call.bytes = call.bytes.saturating_add(u64::from(n));
    if call.bytes > max {
        return Err(abi(&format!(
            "the plugin handed back more than max_output_bytes ({max})"
        )));
    }
    c.read(ptr, n)
        .map(<[u8]>::to_vec)
        .map_err(|_| abi("a string outside the plugin's memory"))
}

/// Writes `v` at `buf`, up to `cap` bytes, and returns `v`'s length.
fn give(c: &mut Caller<'_, Host>, buf: u32, cap: u32, v: &[u8]) -> Result<i32, Trap> {
    let n = v.len().min(usize::try_from(cap).unwrap_or(usize::MAX));
    if n > 0 {
        c.write(buf, v.get(..n).unwrap_or(v))
            .map_err(|_| abi("a buffer outside the plugin's memory"))?;
    }
    Ok(i32::try_from(v.len()).unwrap_or(i32::MAX))
}

/// Adds the sync ABI's host functions, and the request ABI's `request_get` and `log`, to `l`.
#[allow(clippy::too_many_lines)]
pub(crate) fn link(l: &mut Linker<Host>) -> Result<(), LinkError> {
    l.func_wrap(
        SYNC_MODULE,
        "input",
        |c: C<'_, '_>, (buf, cap): (u32, u32)| {
            let input = std::mem::take(&mut call_of(c)?.input);
            let r = give(c, buf, cap, &input);
            call_of(c)?.input = input;
            r
        },
    )?;
    l.func_wrap(
        SYNC_MODULE,
        "record_emit",
        |c: C<'_, '_>, (i, ptr, n): (i32, u32, u32)| {
            call_of(c)?.index("record_emit", i64::from(i))?;
            let b = take(c, ptr, n)?;
            let rec = std::str::from_utf8(&b)
                .map_err(|_| "not UTF-8".to_owned())
                .and_then(Record::from_json)
                .map_err(|e| abi(&format!("record_emit: {e}")))?;
            let at = usize::try_from(i).unwrap_or_default();
            call_of(c)?.outs.push((at, rec));
            Ok(())
        },
    )?;
    l.func_wrap(
        SYNC_MODULE,
        "records_emit",
        |c: C<'_, '_>, (ptr, n): (u32, u32)| {
            let b = take(c, ptr, n)?;
            let call = call_of(c)?;
            let batch = call.batch.take();
            let r = emit_binary(call, batch.as_ref(), &b);
            call.batch = batch;
            r
        },
    )?;
    l.func_wrap(
        SYNC_MODULE,
        "fail",
        |c: C<'_, '_>, (i, ptr, n): (i32, u32, u32)| {
            call_of(c)?;
            let msg = field(c, ptr, n)?;
            let call = call_of(c)?;
            let count = call.n;
            if i == -1 {
                call.fail_msg = Some(msg);
                return Ok(());
            }
            let at = usize::try_from(i)
                .ok()
                .filter(|i| *i < count)
                .ok_or_else(|| abi(&format!("fail names record {i} of {count}")))?;
            if call.fails.len() >= count {
                return Err(abi("more fails than records"));
            }
            call.fails.push((at, msg));
            Ok(())
        },
    )?;
    l.func_wrap(
        SYNC_MODULE,
        "output",
        |c: C<'_, '_>, (ptr, n): (u32, u32)| {
            let b = take(c, ptr, n)?;
            call_of(c)?.output.extend_from_slice(&b);
            Ok(())
        },
    )?;
    l.func_wrap(
        SYNC_MODULE,
        "checkpoint",
        |c: C<'_, '_>, (ptr, n): (u32, u32)| {
            call_of(c)?;
            let b = read(c, ptr, n, MAX_CHECKPOINT, "a checkpoint longer than 64 KiB")?;
            let s = String::from_utf8(b)
                .ok()
                .filter(|s| json::parse(s).is_ok())
                .ok_or_else(|| abi("a checkpoint that is not JSON"))?;
            call_of(c)?.checkpoint = Some(s);
            Ok(())
        },
    )?;
    l.func_wrap(
        SYNC_MODULE,
        "http_request",
        |c: C<'_, '_>, (ptr, n): (u32, u32)| -> Result<i32, Trap> {
            connector(c, "make HTTP requests")?;
            let b = read(c, ptr, n, MAX_REQUEST, "an HTTP request longer than 16 MiB")?;
            let req = HttpReq::parse(&b).map_err(|e| abi(&format!("http_request: {e}")))?;
            let target = Target::parse(&req.url).ok_or_else(|| {
                abi(&format!(
                    "http_request: {:?} is not an http or https URL",
                    req.url
                ))
            })?;
            let shared = Arc::clone(&c.state().shared);
            if !allowed(shared.allow.as_deref().unwrap_or_default(), &target) {
                return Err(abi(&format!(
                    "http_request: the host {} is not in allow_hosts",
                    target.authority
                )));
            }
            let call = call_of(c)?;
            call.status = 0;
            call.headers = Headers::new();
            call.body = Vec::new();
            call.http_err = None;
            let Some(client) = &shared.client else {
                call.http_err = Some("no HTTP client: the pipeline runs without an engine".into());
                return Ok(-1);
            };
            let stop = Arc::clone(&call.stop);
            let deadline = c.deadline();
            match send(c, client, req, deadline, &stop)? {
                Ok(resp) => {
                    let call = call_of(c)?;
                    call.status = resp.status;
                    call.headers = resp.headers;
                    call.body = resp.body;
                    Ok(i32::from(resp.status))
                }
                Err(e) => {
                    call_of(c)?.http_err = Some(e);
                    Ok(-1)
                }
            }
        },
    )?;
    l.func_wrap(
        SYNC_MODULE,
        "http_response",
        |c: C<'_, '_>, (part, buf, cap): (u32, u32, u32)| -> Result<i32, Trap> {
            let call = connector(c, "make HTTP requests")?;
            let v = match part {
                0 if call.status != 0 => std::mem::take(&mut call.body),
                1 => match &call.http_err {
                    Some(e) => e.clone().into_bytes(),
                    None => return Ok(-1),
                },
                _ => return Ok(-1),
            };
            let r = give(c, buf, cap, &v);
            if part == 0 {
                call_of(c)?.body = v;
            }
            r
        },
    )?;
    l.func_wrap(
        SYNC_MODULE,
        "http_header",
        |c: C<'_, '_>, (np, nl, buf, cap): (u32, u32, u32, u32)| -> Result<i32, Trap> {
            connector(c, "make HTTP requests")?;
            let name = field(c, np, nl)?;
            let v = call_of(c)?
                .headers
                .get(&name)
                .map(|v| v.as_bytes().to_vec());
            match v {
                Some(v) => give(c, buf, cap, &v),
                None => Ok(-1),
            }
        },
    )?;
    l.func_wrap(SYNC_MODULE, "sleep", |c: C<'_, '_>, (ms,): (u32,)| {
        let stop = Arc::clone(&connector(c, "sleep")?.stop);
        let until = Instant::now().checked_add(Duration::from_millis(u64::from(ms)));
        loop {
            if c.is_interrupted() || stop.load(Ordering::Acquire) {
                return Ok(());
            }
            let now = Instant::now();
            let end = match (until, c.deadline()) {
                (Some(u), Some(d)) => u.min(d),
                (u, d) => u.or(d).unwrap_or(now),
            };
            let left = end.saturating_duration_since(now);
            if left.is_zero() {
                return Ok(());
            }
            // A thread of the pool, never an I/O thread's.
            std::thread::sleep(left.min(WAKE));
        }
    })?;
    l.func_wrap(
        HOST_MODULE,
        "request_get",
        |c: C<'_, '_>, (f, buf, cap): (u32, u32, u32)| -> Result<i32, Trap> {
            call_of(c)?;
            if f != FIELD_CONFIG {
                return Ok(-1);
            }
            let config = c.state().shared.config.clone();
            give(c, buf, cap, config.as_bytes())
        },
    )?;
    l.func_wrap(
        HOST_MODULE,
        "log",
        |c: C<'_, '_>, (level, ptr, n): (i32, u32, u32)| {
            call_of(c)?;
            let level = match level {
                i32::MIN..=-1 => Level::Debug,
                0..=3 => Level::Info,
                4..=7 => Level::Warn,
                _ => Level::Error,
            };
            if !akit_observe::logger::enabled(Logger::Plugin, level) && !cfg!(test) {
                return Ok(());
            }
            let msg = field(c, ptr, n)?;
            let shared = Arc::clone(&c.state().shared);
            if shared.may_log() {
                let msg: String = msg.chars().flat_map(char::escape_debug).collect();
                akit_observe::logger::log(
                    Logger::Plugin,
                    level,
                    format_args!("wasm sync plugin {}: {msg}", shared.path),
                );
            }
            Ok(())
        },
    )?;
    Ok(())
}

/// Reads the records in the binary form `b` holds, each after its index, out of one copy of it.
fn emit_binary(call: &mut Call, batch: Option<&BinaryBatch>, b: &[u8]) -> Result<(), Trap> {
    let mut r = BinaryReader::new(b);
    while r.more() {
        let u = r
            .uvarint()
            .map_err(|e| abi(&format!("records_emit: {e}")))?;
        let i = call.index(
            "records_emit",
            i64::try_from(u.min(1 << 31)).unwrap_or(i64::MAX),
        )?;
        let rec = r
            .record_of(batch, i)
            .map_err(|e| abi(&format!("records_emit: record {i}: {e}")))?;
        call.outs.push((i, rec));
    }
    Ok(())
}

/// What `http_request` takes.
#[derive(Debug, Default)]
struct HttpReq {
    method: String,
    url: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl HttpReq {
    fn parse(b: &[u8]) -> Result<HttpReq, String> {
        let src = std::str::from_utf8(b).map_err(|_| "not UTF-8".to_owned())?;
        let node = json::parse(src)?;
        let json::Kind::Obj(members) = node.kind else {
            return Err("not a JSON object".into());
        };
        let mut r = HttpReq::default();
        let text = |n: &json::Node, what: &str| match &n.kind {
            json::Kind::Str(s) => Ok(s.clone()),
            json::Kind::Null => Ok(String::new()),
            _ => Err(format!("{what} is not a string")),
        };
        for (k, v) in &members {
            match k.as_str() {
                "method" => r.method = text(v, "method")?,
                "url" => r.url = text(v, "url")?,
                "body" => r.body = text(v, "body")?,
                "headers" => match &v.kind {
                    json::Kind::Obj(hs) => {
                        for (name, value) in hs {
                            r.headers
                                .push((name.clone(), text(value, "a header's value")?));
                        }
                    }
                    json::Kind::Null => {}
                    _ => return Err("headers is not an object".into()),
                },
                _ => {}
            }
        }
        if r.method.is_empty() {
            "GET".clone_into(&mut r.method);
        }
        if !r.method.bytes().all(is_tchar) {
            return Err(format!("invalid method {:?}", r.method));
        }
        for (name, value) in &r.headers {
            if name.is_empty() || !name.bytes().all(is_tchar) {
                return Err(format!("invalid header field name {name:?}"));
            }
            if value.bytes().any(|b| matches!(b, b'\r' | b'\n' | 0)) {
                return Err(format!("invalid header field value for {name:?}"));
            }
        }
        Ok(r)
    }
}

/// Whether `b` may be in a token (RFC 9110, section 5.6.2).
fn is_tchar(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)
}

/// An `http` or `https` URL's host and port.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Target {
    /// The host, lower case, without brackets.
    pub(crate) host: String,
    /// The port, the scheme's when the URL names none.
    pub(crate) port: String,
    /// The URL's host and port as written.
    pub(crate) authority: String,
}

impl Target {
    /// `url`'s host and port, if it is an `http` or `https` URL with a host.
    pub(crate) fn parse(url: &str) -> Option<Target> {
        let (scheme, rest) = url.split_once("://")?;
        let default = match scheme.to_ascii_lowercase().as_str() {
            "http" => "80",
            "https" => "443",
            _ => return None,
        };
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = rest.get(..end)?;
        if authority.is_empty() || authority.contains('@') {
            return None;
        }
        let (host, port) = split_host_port(authority)?;
        if host.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some(Target {
            host: host.to_ascii_lowercase(),
            port: if port.is_empty() {
                default.to_owned()
            } else {
                port.to_owned()
            },
            authority: authority.to_owned(),
        })
    }
}

/// `a`'s host and port (empty when it names none): `host`, `host:port`, `[v6]`, `[v6]:port`.
fn split_host_port(a: &str) -> Option<(&str, &str)> {
    if let Some(rest) = a.strip_prefix('[') {
        let (h, after) = rest.split_once(']')?;
        return match after {
            "" => Some((h, "")),
            p => Some((h, p.strip_prefix(':')?)),
        };
    }
    match a.split_once(':') {
        Some((h, p)) if !p.contains(':') => Some((h, p)),
        Some(_) => Some((a, "")),
        None => Some((a, "")),
    }
}

/// Whether `allow` lets a plugin reach `t` (fit's `allowed`): an entry names a host, any port,
/// or `host:port`, or `*.domain` for its subdomains.
pub(crate) fn allowed(allow: &[String], t: &Target) -> bool {
    allow.iter().any(|a| {
        let a = a.to_ascii_lowercase();
        let (h, p) = split_host_port(&a).unwrap_or((a.as_str(), ""));
        if !p.is_empty() && p != t.port {
            return false;
        }
        h == t.host
            || h.strip_prefix('*')
                .is_some_and(|dot| dot.starts_with('.') && t.host.ends_with(dot))
    })
}

/// A response's parts a connector reads.
struct Resp {
    status: u16,
    headers: Headers,
    body: Vec<u8>,
}

/// Sends `req` on `client` and waits for its response, within the call's `deadline`, on the
/// pool's thread (never an I/O thread: the client runs on the engine's). A call stopped while it
/// waits traps; a request that fails is its error, for the plugin.
fn send(
    c: &Caller<'_, Host>,
    client: &Client,
    req: HttpReq,
    deadline: Option<Instant>,
    stop: &AtomicBool,
) -> Result<Result<Resp, String>, Trap> {
    let left = deadline.map_or(Duration::from_secs(30), |d| {
        d.saturating_duration_since(Instant::now())
    });
    if left.is_zero() {
        return Err(abi(
            "the call's timeout passed waiting for an HTTP response",
        ));
    }
    let token = CancelToken::new();
    let mut r = ClientRequest::new(akio_http::Method::parse(&req.method), &req.url)
        .timeout(left)
        .cancel_with(&token);
    for (k, v) in &req.headers {
        r = r.header(k, v);
    }
    if !req.body.is_empty() {
        r = r.body(req.body.into_bytes());
    }
    let (tx, rx) = mpsc::sync_channel(1);
    // On the client's thread: hands the outcome over, never waits (room for one).
    client.request(r, move |res| {
        let _ = tx.try_send(res);
    });
    let until = Instant::now().checked_add(left);
    loop {
        match rx.recv_timeout(WAKE) {
            Ok(Ok(resp)) => {
                return Ok(Ok(Resp {
                    status: resp.status,
                    headers: resp.headers,
                    body: resp.body,
                }));
            }
            Ok(Err(e)) => return Ok(Err(e.to_string())),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Ok(Err("the HTTP client dropped the request".into()));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if c.is_interrupted() || stop.load(Ordering::Acquire) {
            token.cancel();
            return Err(Trap::Interrupted);
        }
        if until.is_none_or(|u| Instant::now() >= u) {
            token.cancel();
            return Err(abi(
                "the call's timeout passed waiting for an HTTP response",
            ));
        }
    }
}
