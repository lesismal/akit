//! The tracker's console (I151, fit's `bittorrent/tracker/api.go`): its statistics, read-only, at
//! `GET /api/stats`, `/api/torrents` (the allow-list's, paged by `offset` and `limit`, at most
//! 1,000; a public tracker's, those its store has peers of, ordered by info hash and paged by
//! `offset` or `after`, walked through akio's `TrackerServer::range`, A285, off the I/O thread)
//! and `/api/torrents/<hash>`. A private tracker's (`auth`, I159) `/api/passkey?user=` gives a
//! user's passkey.

use std::fmt::Write as _;

use akio_http::Context;
use akit_config::bittorrent::parse_info_hash;
use akit_config::value::write_string;
use akit_roles::pages::{Module, fail, json, no_endpoint};

use super::{Stats, TorrentStats, stats_of, torrent_of, with_snap};

/// fit's `MaxListed`: the most torrents a page of the list holds.
pub(crate) const MAX_LISTED: usize = 1000;

/// The role's module of the pages.
#[derive(Debug)]
pub(crate) struct Pages {
    key: usize,
}

impl Pages {
    pub(crate) fn new(key: usize) -> Pages {
        Pages { key }
    }
}

const NOT_RUNNING: &str = "bittorrent.tracker: the tracker does not run";

fn stats_json(s: &Stats) -> String {
    let mut b = String::from("{");
    let _ = write!(
        b,
        "\"torrents\":{},\"peers\":{},\"announces\":{},\"scrapes\":{},\"refused\":{{",
        s.torrents, s.peers, s.announces, s.scrapes
    );
    for (i, (name, n)) in s.refused.iter().enumerate() {
        if i > 0 {
            b.push(',');
        }
        write_string(&mut b, name);
        let _ = write!(b, ":{n}");
    }
    let _ = write!(b, "}},\"private\":{},\"allowed\":{}", s.private, s.allowed);
    if let Some(u) = s.udp {
        b.push_str(",\"udp\":");
        write_string(&mut b, &u.to_string());
    }
    let _ = write!(
        b,
        ",\"max_torrents\":{},\"max_peers\":{}",
        s.max_torrents, s.max_peers
    );
    if let Some(st) = &s.store {
        // fit's `sharedstore.Status`, with a store (I159).
        b.push_str(",\"store\":{\"kind\":");
        write_string(&mut b, st.kind);
        let _ = write!(b, ",\"reachable\":{}", st.reachable);
        if !st.error.is_empty() {
            b.push_str(",\"error\":");
            write_string(&mut b, &st.error);
        }
        let _ = write!(
            b,
            ",\"torrents\":{},\"peers\":{},\"local_torrents\":{},\"local_peers\":{},\
             \"queued\":{},\"cached\":{},\"written\":{},\"dropped\":{},\"refused\":{},\
             \"failed\":{}}}",
            st.torrents,
            st.peers,
            st.local_torrents,
            st.local_peers,
            st.queued,
            st.cached,
            st.written,
            st.dropped,
            st.refused,
            st.failed
        );
    }
    b.push_str("}\n");
    b
}

fn torrent_json(b: &mut String, t: &TorrentStats) {
    b.push_str("{\"info_hash\":");
    write_string(b, &t.info_hash);
    let _ = write!(
        b,
        ",\"seeders\":{},\"leechers\":{},\"completed\":{},\"tracked\":{}}}",
        t.seeders, t.leechers, t.completed, t.tracked
    );
}

fn query<'a>(target: &'a str, key: &str) -> Option<&'a str> {
    let q = target.split_once('?').map_or("", |(_, q)| q);
    q.split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v)
}

fn query_usize(target: &str, key: &str) -> usize {
    query(target, key).and_then(|v| v.parse().ok()).unwrap_or(0)
}

impl Module for Pages {
    fn id(&self) -> &'static str {
        super::ID
    }

    fn serve(&self, ctx: &mut Context, _user: &str, path: &str) {
        let get = ctx.req().method == akio_http::Method::Get;
        if get && (path == "/api/passkey" || path == "/api/torrents") {
            // Off the console's I/O thread: a policy not found yet is looked up in akit-media's
            // registry, and a public tracker's list walks its store, as fit's go off its worker.
            let (me, target) = (Pages { key: self.key }, ctx.req().target.clone());
            let path = path.to_owned();
            ctx.detach_to_pool(move |d| d.respond(me.answer(true, &target, &path)));
            return;
        }
        let r = self.answer(get, &ctx.req().target, path);
        ctx.respond(r);
    }
}

impl Pages {
    /// The answer to a request of `path`, its target `target`, a GET when `get`.
    pub(crate) fn answer(&self, get: bool, target: &str, path: &str) -> akio_http::Response {
        if !get {
            return no_endpoint();
        }
        match path {
            "/api/stats" => match stats_of(self.key) {
                Some(s) => json(200, stats_json(&s)),
                None => fail(503, NOT_RUNNING),
            },
            "/api/torrents" => {
                let offset = query_usize(target, "offset");
                let mut limit = query_usize(target, "limit");
                if limit == 0 || limit > MAX_LISTED {
                    limit = MAX_LISTED;
                }
                let after = match query(target, "after").filter(|a| !a.is_empty()) {
                    None => None,
                    Some(a) => match parse_info_hash(a) {
                        Some(h) => Some(h),
                        None => {
                            return fail(
                                400,
                                "after is not an info hash: 40 hex digits (v1) or 64 (v2)",
                            );
                        }
                    },
                };
                self.list(offset, limit, after)
            }
            "/api/passkey" => self.passkey(target, false),
            p => match p.strip_prefix("/api/torrents/") {
                Some(h) => match parse_info_hash(h) {
                    None => fail(400, "not an info hash: 40 hex digits (v1) or 64 (v2)"),
                    Some(h) => match torrent_of(self.key, h) {
                        Some(t) => {
                            let mut b = String::new();
                            torrent_json(&mut b, &t);
                            b.push('\n');
                            json(200, b)
                        }
                        None => fail(503, NOT_RUNNING),
                    },
                },
                None => no_endpoint(),
            },
        }
    }
}

impl Pages {
    /// The passkey of `?user=` of a private tracker's policy (I159, fit's `Passkey`), for the
    /// announce URL `/<passkey>/announce`: `{"passkey"}` as fit's console answers it, or, for
    /// the Admin API (`admin`), `{"user", "passkey"}` and a user asked for. A policy not found
    /// yet is looked up in akit-media's registry: call it off an I/O thread.
    pub(crate) fn passkey(&self, target: &str, admin: bool) -> akio_http::Response {
        let q = target.split_once('?').map_or("", |(_, q)| q);
        let user = q
            .split('&')
            .filter_map(|kv| kv.split_once('='))
            .find(|(k, _)| *k == "user")
            .and_then(|(_, v)| akio_http::message::percent_decode(&v.replace('+', " ")))
            .unwrap_or_default();
        if admin && user.is_empty() {
            return fail(400, "name the user: ?user=");
        }
        with_snap(self.key, |s| {
            let Some(s) = s else {
                return fail(503, NOT_RUNNING);
            };
            let Some(g) = &s.auth else {
                return fail(
                    404,
                    "bittorrent.tracker: the tracker is public: it takes no passkeys",
                );
            };
            let Some(p) = g.policy() else {
                return fail(
                    404,
                    "bittorrent.tracker: the tracker's passkeys are not available",
                );
            };
            match p.passkey(&user) {
                Ok(k) => {
                    let mut b = String::from("{");
                    if admin {
                        b.push_str("\"user\":");
                        write_string(&mut b, &user);
                        b.push(',');
                    }
                    b.push_str("\"passkey\":");
                    write_string(&mut b, &k);
                    b.push_str("}\n");
                    json(200, b)
                }
                Err(e) => fail(404, &e),
            }
        })
    }

    /// A page of the allow-list's torrents with their statistics, or of a public tracker's
    /// store (fit's `ListTorrents`). The store is walked a shard at a time: call it off an I/O
    /// thread.
    fn list(&self, offset: usize, limit: usize, after: Option<[u8; 20]>) -> akio_http::Response {
        with_snap(self.key, |s| {
            let Some(s) = s else {
                return fail(503, NOT_RUNNING);
            };
            let Some(a) = &s.allow else {
                return list_store(s, offset, limit, after);
            };
            if after.is_some() {
                return fail(
                    400,
                    "bittorrent.tracker: after pages a public tracker's torrents; a tracker with \
                     an allow-list is paged by offset",
                );
            }
            let from = offset.min(a.list.len());
            let to = from.saturating_add(limit).min(a.list.len());
            let mut b = String::from("{\"torrents\":[");
            for (i, h) in a.list.get(from..to).unwrap_or(&[]).iter().enumerate() {
                if i > 0 {
                    b.push(',');
                }
                torrent_json(
                    &mut b,
                    &super::serve::torrent_stats(&s.server, s.shared.as_deref(), *h),
                );
            }
            let _ = writeln!(
                b,
                "],\"total\":{},\"source\":\"allow_list\"}}",
                a.list.len()
            );
            json(200, b)
        })
    }
}

/// A page of the torrents the snap's store has peers of, ordered by info hash, past `after`
/// (fit's `ListTorrents` of a public tracker): the `offset + limit` smallest info hashes are
/// kept as the store is walked, so a call takes memory in those only. With a shared store
/// (I159), the torrents of every instance, read from it, waiting for it.
fn list_store(
    s: &super::Snap,
    offset: usize,
    limit: usize,
    after: Option<[u8; 20]>,
) -> akio_http::Response {
    use std::collections::BinaryHeap;
    // A max-heap of the `keep` smallest info hashes past `after`, and one more, which says
    // whether there is a next page.
    let keep = offset.saturating_add(limit);
    let mut top: BinaryHeap<([u8; 20], (u32, u32, u32))> = BinaryHeap::new();
    let mut total = 0usize;
    s.range(&mut |h, st| {
        if after.is_some_and(|a| h <= a) {
            return true;
        }
        total = total.saturating_add(1);
        let e = (h, (st.complete, st.incomplete, st.downloaded));
        if top.len() <= keep {
            top.push(e);
        } else if top.peek().is_some_and(|m| h < m.0) {
            top.pop();
            top.push(e);
        }
        true
    });
    let mut v = top.into_sorted_vec();
    let more = v.len() > keep;
    v.truncate(keep);
    let page = v.get(offset.min(v.len())..).unwrap_or(&[]);
    let mut b = String::from("{\"torrents\":[");
    for (i, (h, (seeders, leechers, completed))) in page.iter().enumerate() {
        if i > 0 {
            b.push(',');
        }
        torrent_json(
            &mut b,
            &TorrentStats {
                info_hash: super::serve::hex(h),
                seeders: *seeders,
                leechers: *leechers,
                completed: *completed,
                tracked: true,
            },
        );
    }
    let _ = write!(b, "],\"total\":{total},\"source\":\"store\"");
    if let (true, Some((h, _))) = (more, page.last()) {
        b.push_str(",\"next\":");
        write_string(&mut b, &super::serve::hex(h));
    }
    b.push_str("}\n");
    json(200, b)
}
