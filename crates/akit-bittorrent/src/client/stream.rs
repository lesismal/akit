//! `bt_stream` (I155, fit's `handler/btstream`): a route's handler serving a file of a torrent of
//! the `bittorrent.client` role of its engine over HTTP, with Range, while the torrent
//! downloads, so that a browser or a player plays it as it streams in.
//!
//! A file's URL is `<prefix><info hash>/<file path>` (the path as the torrent lists it, its name
//! first), `<prefix><info hash>/<file index>`, or `<prefix><info hash>/` for the torrent's largest
//! file. With `magnet`, a URL whose query carries `magnet=<a magnet link of that torrent>` adds
//! the torrent when the role does not have it, marked temporary: such torrents are bounded in
//! number (`max_temporary`) and in the bytes they want (`max_temporary_bytes`), download only the
//! files streamed, and are removed with their data `temporary_ttl` after their last stream ended
//! ([`super::temporary`]).
//!
//! Nothing here blocks an I/O thread. A request takes a slot of `max_streams` (503 past it) and
//! is detached to akio's logical pool, where the role's API is called (it reads and writes the
//! state files), a magnet link's info is waited for (`Torrent::wait_metadata`, within
//! `info_timeout`, akio's pool standing in for the thread meanwhile) and the file and range are
//! picked. The body is then read with akio-bittorrent's `Reader` (akio's A287): each read of 64
//! KiB asks for its pieces before any other, the pieces after it up to `readahead_bytes` next,
//! and completes on the client's disk pool, where it is written to the response without
//! waiting; once the client has more than a chunk queued the next read waits for the queue to
//! drain (`BodyStream::on_drain`), so a slow client holds its slot and about two chunks, never a
//! thread. A read waits at most `read_timeout` for its pieces (akio's timer): past it a response
//! not begun is answered 504, one begun cut short; a client that stops reading is cut by the
//! engine's write timeout (`limits.write_stall_timeout`).

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use akio_bittorrent::client::{Reader, Torrent};
use akio_bittorrent::magnet::Magnet;
use akio_http::{BodyStream, Context, Detached, Headers, Response};
use akit_config::bittorrent::BtStream as Params;
use akit_config::media::MediaAction;
use akit_media::http::HandlerAuth;
use akit_runtime::upstream::EngineSlot;
use akit_runtime::{Handler, HandlerParams, Provision, ProvisionError, Provisioned};

use super::temporary::Hold;
use super::{AddRequest, ApiError, ClientApi, Source, lock, state};

/// What a stream reads and writes at a time, and the most it lets the client have queued
/// before it waits for the queue to drain.
const CHUNK: u64 = 64 << 10;

/// The handler.
struct BtStream {
    engine: EngineSlot,
    cfg: Arc<Cfg>,
    auth: HandlerAuth,
}

/// The params, with their defaults.
struct Cfg {
    prefix: String,
    max_streams: usize,
    read_timeout: Duration,
    readahead: u64,
    magnet: bool,
    info_timeout: Duration,
    max_temp: usize,
    max_temp_bytes: u64,
    ttl: Duration,
    cache_control: String,
    cors: String,
    /// The responses streaming now.
    active: AtomicUsize,
    /// The body bytes handed to the connections.
    sent: AtomicU64,
}

/// What a request asks for.
#[derive(Clone)]
struct Want {
    id: String,
    sel: String,
    /// The torrent's largest file.
    largest: bool,
    magnet: String,
    /// Its credentials, for `publish` when it adds its torrent.
    creds: Option<akit_media::auth::Credentials>,
}

/// A slot of `max_streams`, given back when dropped.
struct Slot(Arc<Cfg>);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::AcqRel);
    }
}

/// A plain text answer, boxed: what the steps of a stream return when they answer it.
type Answer = Box<Response>;

fn text(status: u16, msg: &str, cors: &str) -> Answer {
    let mut r = Box::new(Response::with_body(
        status,
        "text/plain; charset=utf-8",
        format!("{msg}\n").into_bytes(),
    ));
    if !cors.is_empty() {
        r.headers.set("Access-Control-Allow-Origin", cors);
    }
    r
}

fn text_retry(status: u16, msg: &str, cors: &str, retry: &str) -> Answer {
    let mut r = text(status, msg, cors);
    r.headers.set("Retry-After", retry);
    r
}

/// Whether `id` is a torrent's ID: 40 lowercase hex digits.
fn valid_id(id: &str) -> bool {
    id.len() == 40
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl akio_http::Service for BtStream {
    fn call(&self, ctx: &mut Context) {
        let cfg = &self.cfg;
        let method = ctx.req().method.as_str().to_owned();
        if method != "GET" && method != "HEAD" {
            let mut r = text(405, "only GET and HEAD", &cfg.cors);
            r.headers.set("Allow", "GET, HEAD");
            return ctx.respond(*r);
        }
        let path = ctx.req().path().to_owned();
        let Some(rest) = path.strip_prefix(cfg.prefix.as_str()) else {
            return ctx.respond(*text(
                404,
                "no torrent in the path: <prefix><info hash>/<file path or index>",
                &cfg.cors,
            ));
        };
        let (id, sel, slash) = match rest.split_once('/') {
            Some((i, s)) => (i.to_ascii_lowercase(), s.to_owned(), true),
            None => (rest.to_ascii_lowercase(), String::new(), false),
        };
        if !valid_id(&id) {
            return ctx.respond(*text(
                404,
                "no torrent in the path: <prefix><info hash>/<file path or index>",
                &cfg.cors,
            ));
        }
        let sel_empty = sel.is_empty();
        let sel = akio_http::message::percent_decode(&sel).unwrap_or(sel);
        let magnet = ctx
            .req()
            .query()
            .filter(|q| q.contains("magnet="))
            .and_then(|q| akit_media::http::query_param(q, "magnet"))
            .unwrap_or_default();
        if !magnet.is_empty() {
            if !cfg.magnet {
                return ctx.respond(*text(
                    403,
                    "adding a torrent by magnet link is off",
                    &cfg.cors,
                ));
            }
            if magnet.len() > state::MAX_MAGNET_BYTES {
                return ctx.respond(*text(
                    400,
                    &format!(
                        "the magnet link is longer than {} bytes",
                        state::MAX_MAGNET_BYTES
                    ),
                    &cfg.cors,
                ));
            }
            match Magnet::parse(&magnet) {
                Err(e) => {
                    return ctx.respond(*text(400, &format!("not a magnet link: {e}"), &cfg.cors));
                }
                Ok(m) if super::hex(&m.info_hash.0) != id => {
                    return ctx.respond(*text(
                        400,
                        "the magnet link is of another torrent than the path's",
                        &cfg.cors,
                    ));
                }
                Ok(_) => {}
            }
        }
        let api = self
            .engine
            .get()
            .map(crate::tracker::key_of)
            .and_then(super::publish_handler::shared_of)
            .filter(|s| lock(&s.run).is_some())
            .map(ClientApi);
        let Some(api) = api else {
            return ctx.respond(*text_retry(
                503,
                "the bittorrent.client role does not run",
                &cfg.cors,
                "5",
            ));
        };
        let mut want = Want {
            id: id.clone(),
            sel,
            largest: !slash || sel_empty,
            magnet,
            creds: None,
        };
        if self.auth.named() && !want.magnet.is_empty() {
            want.creds = Some(akit_media::http::credentials(ctx.req()));
        }
        // The torrent's resource, as a signed URL is signed for: the path up to and with the
        // '/' after its info hash.
        let mut resource = format!("{}{}", cfg.prefix, &rest[..id.len().min(rest.len())]);
        if slash {
            resource.push('/');
        }
        let (cfg2, auth) = (Arc::clone(cfg), self.auth.clone());
        let cors = cfg.cors.clone();
        self.auth.guard_resource(
            ctx,
            &format!("bt/{id}"),
            &resource,
            &cors,
            move |ctx, _access| start(ctx, cfg2, auth, api, want),
        );
    }
}

/// Takes a slot of `max_streams` for the request and opens its stream on the pool, or answers
/// 503.
fn start(ctx: &mut Context, cfg: Arc<Cfg>, auth: HandlerAuth, api: ClientApi, want: Want) {
    if cfg.active.fetch_add(1, Ordering::AcqRel) >= cfg.max_streams {
        cfg.active.fetch_sub(1, Ordering::AcqRel);
        return ctx.respond(*text_retry(
            503,
            "max_streams responses are streaming already",
            &cfg.cors,
            "1",
        ));
    }
    let slot = Slot(Arc::clone(&cfg));
    let head = ctx.req().method.as_str() == "HEAD";
    let headers = RequestHeaders {
        range: ctx.header("Range").unwrap_or("").to_owned(),
        if_range: ctx.header("If-Range").unwrap_or("").to_owned(),
        if_none_match: ctx.header("If-None-Match").unwrap_or("").to_owned(),
        head,
    };
    // A full pool answers 503 and drops the closure, and the slot with it.
    ctx.detach_to_pool(move |d| open(d, &cfg, &auth, &api, &want, headers, slot));
}

/// What of the request's header the response goes by.
struct RequestHeaders {
    range: String,
    if_range: String,
    if_none_match: String,
    head: bool,
}

/// The torrent of `want`, added as a temporary one from its magnet link when the role has not
/// got it, and whether this request added it; the answer when there is none.
fn torrent(
    cfg: &Cfg,
    auth: &HandlerAuth,
    api: &ClientApi,
    want: &Want,
) -> Result<(Torrent, bool), Answer> {
    let cors = cfg.cors.as_str();
    let mut added = false;
    let found = match api.torrent(&want.id) {
        Err(ApiError::NotFound) if !want.magnet.is_empty() => {
            allow_add(cfg, auth, want)?;
            let req = AddRequest::default();
            let r = api.add_temporary(Source::Magnet(want.magnet.clone()), req, cfg.max_temp);
            added = r.is_ok();
            match r {
                // Another request added it first.
                Ok(_) | Err(ApiError::Exists(_)) => api.torrent(&want.id),
                Err(e) => Err(e),
            }
        }
        r => r,
    };
    match found {
        Ok(Some(t)) => Ok((t, added)),
        Ok(None) => Err(text_retry(
            503,
            "the torrent does not run in the client",
            cors,
            "5",
        )),
        Err(ApiError::NotFound) => Err(text(
            404,
            "the bittorrent.client role has no such torrent",
            cors,
        )),
        Err(ApiError::TooManyTemporary) => Err(text_retry(
            503,
            "max_temporary torrents added by magnet link are held already",
            cors,
            "30",
        )),
        Err(ApiError::TooMany) => Err(text_retry(
            503,
            "the bittorrent.client role holds max_torrents torrents already",
            cors,
            "30",
        )),
        Err(ApiError::NotRunning) => Err(text_retry(
            503,
            "the bittorrent.client role does not run",
            cors,
            "5",
        )),
        Err(ApiError::BadRequest(e)) => Err(text(400, &e, cors)),
        Err(e) => Err(text(500, &e.to_string(), cors)),
    }
}

/// Checks that the request may add its torrent: `publish` on its stream, a bcrypt check waited
/// for here, on the pool, within `read_timeout` (a wait one way, on the media pool).
fn allow_add(cfg: &Cfg, auth: &HandlerAuth, want: &Want) -> Result<(), Answer> {
    // The config lets magnet only with auth; a handler made without (a test's) lets anyone add.
    if !auth.named() {
        return Ok(());
    }
    let Some(p) = auth.policy() else {
        return Err(text_retry(
            503,
            "the media_auth policy is not loaded",
            &cfg.cors,
            "1",
        ));
    };
    let stream = format!("bt/{}", want.id);
    let creds = want.creds.clone().unwrap_or_default();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    p.check(MediaAction::Publish, &stream, &creds, move |r| {
        let _ = tx.send(r);
    });
    let r = rx
        .recv_timeout(cfg.read_timeout)
        .unwrap_or(Err(akit_media::auth::Refusal::Busy));
    r.map(|_| ()).map_err(|e| {
        let mut resp = text(
            e.status(),
            &format!("adding a torrent needs publish on {stream}"),
            &cfg.cors,
        );
        if e.status() == 401 {
            resp.headers
                .set("WWW-Authenticate", "Bearer realm=\"akit\"");
        }
        resp
    })
}

/// A file of a torrent: its index in the info dictionary's list, its path (the torrent's name
/// first) and length.
struct File {
    index: usize,
    path: String,
    length: u64,
}

/// The files of `info`, padding left out.
fn files(info: &akio_bittorrent::metainfo::Info) -> Vec<File> {
    info.files
        .iter()
        .enumerate()
        .filter(|(_, f)| !f.padding)
        .map(|(index, f)| File {
            index,
            path: if info.single_file || f.path.is_empty() {
                info.name.clone()
            } else {
                format!("{}/{}", info.name, f.path.join("/"))
            },
            length: f.length,
        })
        .collect()
}

/// The file `want` asks for: the largest; the one of the path; or, for a path of digits no file
/// has, the one of that index (fit's `pickFile`).
fn pick(files: Vec<File>, want: &Want) -> Option<File> {
    if want.largest {
        let mut best: Option<File> = None;
        for f in files {
            if best.as_ref().is_none_or(|b| f.length > b.length) {
                best = Some(f);
            }
        }
        return best;
    }
    let n: Option<usize> = (!want.sel.is_empty()
        && want.sel.len() <= 9
        && want.sel.bytes().all(|b| b.is_ascii_digit()))
    .then(|| want.sel.parse().ok())
    .flatten();
    let mut by_index = None;
    for f in files {
        if f.path == want.sel {
            return Some(f);
        }
        if Some(f.index) == n {
            by_index = Some(f);
        }
    }
    by_index
}

/// Has a temporary torrent download file `index` too, and, when this request added it, that
/// file alone; past `max_temporary_bytes` a torrent just added is removed, a file raised set
/// back, and the request answered 507 (fit's `focus`).
fn focus(cfg: &Cfg, api: &ClientApi, want: &Want, index: usize, added: bool) -> Result<(), Answer> {
    if !api.is_temporary(&want.id).unwrap_or(false) {
        return Ok(());
    }
    let Ok(fs) = api.files(&want.id) else {
        return Ok(());
    };
    let n = fs
        .iter()
        .map(|f| f.index)
        .max()
        .map_or(0, |m| m.saturating_add(1));
    let mut prios = vec![0i64; n.max(index.saturating_add(1))];
    for f in &fs {
        if let Some(p) = prios.get_mut(f.index) {
            *p = i64::from(f.priority);
        }
    }
    let before = prios.clone();
    if added {
        prios.iter_mut().for_each(|p| *p = 0);
    }
    if let Some(p) = prios.get_mut(index) {
        if *p == 0 {
            *p = i64::from(super::inspect::PRIORITY_NORMAL);
        }
    }
    if prios != before {
        if let Err(e) = api.set_file_priorities(&want.id, &prios) {
            return Err(text(500, &e.to_string(), &cfg.cors));
        }
    }
    if api.temporary_bytes().unwrap_or(0) <= cfg.max_temp_bytes {
        return Ok(());
    }
    if added {
        let _ = api.remove_temporary(&want.id);
    } else if prios != before {
        let _ = api.set_file_priorities(&want.id, &before);
    }
    Err(text(
        507,
        "the temporary torrents would want more than max_temporary_bytes",
        &cfg.cors,
    ))
}

/// Opens the stream of `want`, on the pool: the torrent found (or added), held, its info waited
/// for, the file and range picked; then answered, or its body pumped.
fn open(
    d: Detached,
    cfg: &Arc<Cfg>,
    auth: &HandlerAuth,
    api: &ClientApi,
    want: &Want,
    rh: RequestHeaders,
    slot: Slot,
) {
    let cors = cfg.cors.as_str();
    // Held once found; a torrent its linger removed meanwhile is looked up, or added, again.
    let mut found = None;
    for _ in 0..2 {
        let (t, added) = match torrent(cfg, auth, api, want) {
            Ok(x) => x,
            Err(r) => return d.respond(*r),
        };
        if let Some(h) = api.hold(&want.id, cfg.ttl) {
            found = Some((t, added, h));
            break;
        }
    }
    let Some((t, added, hold)) = found else {
        return d.respond(*text_retry(503, "the torrent was removed", cors, "1"));
    };
    if !t.wait_metadata(cfg.info_timeout) {
        return d.respond(*text(
            504,
            "the torrent's info did not arrive from peers within info_timeout",
            cors,
        ));
    }
    let Some(info) = t.info() else {
        return d.respond(*text_retry(503, "the torrent was removed", cors, "1"));
    };
    let Some(f) = pick(files(&info), want) else {
        return d.respond(*text(404, "the torrent has no such file", cors));
    };
    if let Err(r) = focus(cfg, api, want, f.index, added) {
        return d.respond(*r);
    }
    let size = f.length;
    let etag = format!("\"{}-{}\"", want.id, f.index);
    let mut hdr = Headers::new();
    hdr.set("Content-Type", content_type(&f.path));
    hdr.set("Accept-Ranges", "bytes");
    hdr.set("ETag", etag.as_str());
    if !cfg.cache_control.is_empty() {
        hdr.set("Cache-Control", cfg.cache_control.as_str());
    }
    if !cfg.cors.is_empty() {
        hdr.set("Access-Control-Allow-Origin", cfg.cors.as_str());
        hdr.set(
            "Access-Control-Expose-Headers",
            "Content-Range, Content-Length, Accept-Ranges, Etag",
        );
    }
    if none_match(&rh.if_none_match, &etag) {
        let mut r = Response::new(304);
        r.headers = hdr;
        return d.respond(r);
    }
    let mut range = rh.range.as_str();
    if !rh.if_range.is_empty() && rh.if_range != etag {
        // A validator of another version, or a date: the whole file.
        range = "";
    }
    let Some((start, n, partial)) = parse_range(range, size) else {
        hdr.set("Content-Range", format!("bytes */{size}"));
        hdr.set("Content-Type", "text/plain; charset=utf-8");
        let mut r = Response::new(416);
        r.headers = hdr;
        r.body = b"the range is past the file's end\n".to_vec();
        return d.respond(r);
    };
    let status = if partial {
        hdr.set(
            "Content-Range",
            format!(
                "bytes {start}-{}/{size}",
                start.saturating_add(n).saturating_sub(1)
            ),
        );
        206
    } else {
        200
    };
    hdr.set("Content-Length", n.to_string());
    if rh.head || n == 0 {
        if let Some(b) = d.stream_response(status, hdr) {
            b.finish();
        }
        return;
    }
    let Some(mut reader) = t.reader(f.index) else {
        return d.respond(*text(404, "the torrent has no such file", cors));
    };
    reader.set_readahead(cfg.readahead);
    let pump = Arc::new(Pump {
        cfg: Arc::clone(cfg),
        reader: Mutex::new(Some(Arc::new(reader))),
        pos: Mutex::new(Pos {
            at: start,
            left: n,
            seq: 0,
            done: false,
            timer: None,
            hold: Some(hold),
            slot: Some(slot),
        }),
        out: Mutex::new(Out::Waiting(Box::new(d), status, hdr)),
    });
    let gone = Arc::downgrade(&pump);
    if let Out::Waiting(d, ..) = &mut *lock(&pump.out) {
        d.on_gone(move || {
            if let Some(p) = gone.upgrade() {
                p.end();
            }
        });
    }
    pump.read_next();
}

/// Where a stream's body goes: the request, until its first chunk is read (so that a read that
/// fails first is answered), then the body.
enum Out {
    Waiting(Box<Detached>, u16, Headers),
    Body(BodyStream),
    Gone,
}

/// Where a stream's reads are, and what it holds until it ends.
struct Pos {
    at: u64,
    left: u64,
    /// The read under way, which a timer or a completion of an earlier one does not match.
    seq: u64,
    done: bool,
    timer: Option<akio::timer::SendTimer>,
    hold: Option<Hold>,
    slot: Option<Slot>,
}

/// A response pumped from a [`Reader`]: a read at a time, each written as it completes, the next
/// started once the client has taken enough (see the module's text). Its locks are never held
/// together but in `got`'s write, where `out` is held while `on_drain` may run `read_next`,
/// which takes `pos` alone.
struct Pump {
    cfg: Arc<Cfg>,
    reader: Mutex<Option<Arc<Reader>>>,
    pos: Mutex<Pos>,
    out: Mutex<Out>,
}

impl Pump {
    /// Starts the next read, under `read_timeout`.
    fn read_next(self: &Arc<Self>) {
        let (at, len, seq) = {
            let mut p = lock(&self.pos);
            if p.done {
                return;
            }
            p.seq = p.seq.wrapping_add(1);
            let me = Arc::downgrade(self);
            let seq = p.seq;
            p.timer = akio::timer::after_send(self.cfg.read_timeout, move || {
                if let Some(me) = me.upgrade() {
                    me.timed_out(seq);
                }
            })
            .ok();
            (p.at, usize::try_from(p.left.min(CHUNK)).unwrap_or(0), seq)
        };
        let Some(reader) = lock(&self.reader).clone() else {
            return;
        };
        let me = Arc::clone(self);
        reader.read_at(at, len, move |r| me.got(seq, r));
    }

    /// A read's pieces did not come within `read_timeout`: 504 before the body began, cut after.
    fn timed_out(&self, seq: u64) {
        {
            let p = lock(&self.pos);
            if p.done || p.seq != seq {
                return;
            }
        }
        self.fail(
            504,
            "the pieces asked for did not arrive within read_timeout",
            "",
        );
    }

    /// Ends the stream: the client went, or it failed. Its reader, slot and hold go.
    fn end(&self) {
        let (timer, hold, slot) = {
            let mut p = lock(&self.pos);
            p.done = true;
            (p.timer.take(), p.hold.take(), p.slot.take())
        };
        if let Some(t) = timer {
            t.cancel();
        }
        drop((hold, slot));
        lock(&self.reader).take();
        let out = std::mem::replace(&mut *lock(&self.out), Out::Gone);
        // A body unfinished is cut: its connection closes, or its stream is reset.
        drop(out);
    }

    /// Ends the stream after a failure: a response not begun is answered `status`, one begun
    /// cut short.
    fn fail(&self, status: u16, msg: &str, retry: &str) {
        let out = std::mem::replace(&mut *lock(&self.out), Out::Gone);
        self.end();
        if let Out::Waiting(d, ..) = out {
            let r = if retry.is_empty() {
                text(status, msg, &self.cfg.cors)
            } else {
                text_retry(status, msg, &self.cfg.cors, retry)
            };
            d.respond(*r);
        }
    }

    /// A read completed, on the disk pool: written, then the next started, now or once the
    /// client has taken enough.
    fn got(self: &Arc<Self>, seq: u64, r: std::io::Result<Vec<u8>>) {
        let last = {
            let mut p = lock(&self.pos);
            if p.done || p.seq != seq {
                return;
            }
            if let Some(t) = p.timer.take() {
                t.cancel();
            }
            match &r {
                Ok(b) if !b.is_empty() => {
                    let n = u64::try_from(b.len()).unwrap_or(u64::MAX).min(p.left);
                    p.at = p.at.saturating_add(n);
                    p.left = p.left.saturating_sub(n);
                    p.left == 0
                }
                _ => false,
            }
        };
        let data = match r {
            Ok(b) if !b.is_empty() => b,
            Ok(_) => return self.fail(500, "reading the torrent: no progress", ""),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                return self.fail(503, "the torrent was removed", "1");
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                return self.fail(503, "too many reads wait for the torrent's pieces", "1");
            }
            Err(e) => return self.fail(500, &format!("reading the torrent: {e}"), ""),
        };
        let mut out = lock(&self.out);
        if matches!(&*out, Out::Waiting(..)) {
            let Out::Waiting(d, status, hdr) = std::mem::replace(&mut *out, Out::Gone) else {
                return;
            };
            match d.stream_response(status, hdr) {
                Some(b) => *out = Out::Body(b),
                None => {
                    drop(out);
                    return self.end();
                }
            }
        }
        let Out::Body(body) = &*out else {
            drop(out);
            return self.end();
        };
        if body.write(&data).is_err() {
            // The client went, or is too far behind.
            drop(out);
            return self.end();
        }
        self.cfg
            .sent
            .fetch_add(u64::try_from(data.len()).unwrap_or(0), Ordering::Relaxed);
        if last {
            if let Out::Body(b) = std::mem::replace(&mut *out, Out::Gone) {
                b.finish();
            }
            drop(out);
            return self.end();
        }
        if u64::try_from(body.queued_bytes()).unwrap_or(u64::MAX) > CHUNK {
            let me = Arc::clone(self);
            body.on_drain(move || me.read_next());
            return;
        }
        drop(out);
        self.read_next();
    }
}

impl Handler for BtStream {}

/// The part of a file of `size` a `Range` header asks for: its start and length, and whether it
/// is partial; `None` for a range that starts past the end (416). A header left out,
/// malformed, of another unit, or of several ranges asks for the whole file, as RFC 9110 lets a
/// server answer any of these (fit's `parseRange`).
pub(crate) fn parse_range(header: &str, size: u64) -> Option<(u64, u64, bool)> {
    let whole = Some((0, size, false));
    let Some(spec) = header.strip_prefix("bytes=") else {
        return whole;
    };
    if spec.contains(',') {
        return whole;
    }
    let Some((first, last)) = spec.trim().split_once('-') else {
        return whole;
    };
    if first.is_empty() {
        // The last n bytes.
        let Ok(suffix) = last.parse::<u64>() else {
            return whole;
        };
        if suffix == 0 || size == 0 {
            return None;
        }
        let suffix = suffix.min(size);
        return Some((size.saturating_sub(suffix), suffix, true));
    }
    let Ok(from) = first.parse::<u64>() else {
        return whole;
    };
    let mut end = size.saturating_sub(1);
    if !last.is_empty() {
        match last.parse::<u64>() {
            Ok(to) if to >= from => end = end.min(to),
            _ => return whole,
        }
    }
    if from >= size {
        return None;
    }
    Some((from, end.saturating_sub(from).saturating_add(1), true))
}

/// Whether an `If-None-Match` header holds `etag`, or `*`.
fn none_match(header: &str, etag: &str) -> bool {
    !header.is_empty()
        && header.split(',').any(|p| {
            let p = p.trim();
            let p = p.strip_prefix("W/").unwrap_or(p);
            p == "*" || p == etag
        })
}

/// The Content-Types of the files a torrent streams, by their extension: fit's table.
const TYPES: &[(&str, &str)] = &[
    ("mp4", "video/mp4"),
    ("m4v", "video/mp4"),
    ("mkv", "video/x-matroska"),
    ("webm", "video/webm"),
    ("mov", "video/quicktime"),
    ("avi", "video/x-msvideo"),
    ("ts", "video/mp2t"),
    ("m2ts", "video/mp2t"),
    ("mpg", "video/mpeg"),
    ("mpeg", "video/mpeg"),
    ("ogv", "video/ogg"),
    ("flv", "video/x-flv"),
    ("wmv", "video/x-ms-wmv"),
    ("3gp", "video/3gpp"),
    ("mp3", "audio/mpeg"),
    ("m4a", "audio/mp4"),
    ("aac", "audio/aac"),
    ("flac", "audio/flac"),
    ("ogg", "audio/ogg"),
    ("oga", "audio/ogg"),
    ("opus", "audio/ogg"),
    ("wav", "audio/wav"),
    ("mka", "audio/x-matroska"),
    ("wma", "audio/x-ms-wma"),
    ("srt", "application/x-subrip"),
    ("vtt", "text/vtt; charset=utf-8"),
    ("ass", "text/x-ssa"),
    ("ssa", "text/x-ssa"),
    ("txt", "text/plain; charset=utf-8"),
    ("nfo", "text/plain; charset=utf-8"),
    ("pdf", "application/pdf"),
    ("epub", "application/epub+zip"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("png", "image/png"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("zip", "application/zip"),
];

/// The Content-Type of the file at `p`, by its extension.
pub(crate) fn content_type(p: &str) -> &'static str {
    let name = p.rsplit('/').next().unwrap_or(p);
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    TYPES
        .iter()
        .find(|(e, _)| *e == ext)
        .map_or("application/octet-stream", |(_, t)| t)
}

/// The handler module, for the registry.
pub(crate) fn new(
    p: &Provision<'_, HandlerParams>,
) -> Result<Provisioned<dyn Handler>, ProvisionError> {
    let HandlerParams::BtStream(h) = p.params() else {
        return Err(ProvisionError::new(
            "the bt_stream handler's params are not bt_stream's",
        ));
    };
    Ok(Provisioned::new(
        Arc::new(handler(p.env().engine().clone(), h)) as Arc<dyn Handler>,
    ))
}

fn handler(engine: EngineSlot, h: &Params) -> BtStream {
    let auth = HandlerAuth::new(&engine, &h.auth, h.policy.as_ref());
    BtStream {
        engine,
        auth,
        cfg: Arc::new(Cfg {
            prefix: h.prefix_or(),
            max_streams: h.streams(),
            read_timeout: h.read_timeout_or(),
            readahead: h.readahead(),
            magnet: h.magnet,
            info_timeout: h.info_timeout_or(),
            max_temp: h.temporaries(),
            max_temp_bytes: h.temporary_bytes(),
            ttl: h.ttl(),
            cache_control: h.cache_control.clone(),
            cors: h.cors.clone(),
            active: AtomicUsize::new(0),
            sent: AtomicU64::new(0),
        }),
    }
}

/// The handler on `engine` with `params`, for a listener outside a config's routes (tests).
#[must_use]
pub fn service(engine: EngineSlot, params: &Params) -> akit_runtime::HandlerService {
    akit_runtime::HandlerService(Arc::new(handler(engine, params)))
}

#[cfg(test)]
mod tests;
