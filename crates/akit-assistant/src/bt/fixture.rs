//! fit's `fakeBT` (`assistant/bt_test.go`): the Admin API's `/bittorrent` endpoints as
//! akit-bittorrent answers them, over two fixed torrents, Sintel downloading and Big Buck Bunny
//! paused, with a private tracker's passkey in Sintel's tracker URL and magnet link, which never
//! reach the model. Requests are recorded; a pause or a resume changes the torrent's pause.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::too_many_lines,
    unreachable_pub
)]

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use crate::ApiAnswer;
use crate::testkit::answer;

pub(crate) const SINTEL: &str = "08ada5a7a6183aae1e09d831df6748d566095a10";
pub(crate) const BBB: &str = "dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c";
pub(crate) const NEW: &str = "0123456789abcdef0123456789abcdef01234567";
pub(crate) const PASSKEY: &str = "PASSKEY0123456789abcdef";

/// A config whose client has the category films.
pub(crate) const BASE: &str = r#"{"listeners": [{"name": "web", "address": "127.0.0.1:0"}],
"bittorrent": {"client": {"listen": ":6881", "data_dir": "/var/lib/akit/bt", "categories": [{"name": "films"}]}},
"admin": {"address": "127.0.0.1:2019"}}"#;

#[derive(Default)]
pub(crate) struct State {
    /// Every request: method, target, the console's user and body.
    pub(crate) reqs: Vec<String>,
    /// The requests that change something: method, path, user and body.
    pub(crate) changes: Vec<String>,
    pub(crate) paused: HashSet<String>,
    /// The role does not run: 404.
    pub(crate) down: bool,
    /// "METHOD /path" answers this status.
    pub(crate) fail: HashMap<String, u16>,
    /// The torrents the client holds.
    pub(crate) held: HashSet<String>,
    /// The torrents bt_stream added on the fly.
    pub(crate) temp: HashSet<String>,
    /// `/trackers` answered as an earlier akit does: no state, web seeds as bare URLs.
    pub(crate) old_trackers: bool,
}

/// The endpoints' stand-in.
pub(crate) struct FakeBt(pub(crate) Mutex<State>);

impl FakeBt {
    pub(crate) fn new() -> FakeBt {
        let st = State {
            paused: HashSet::from([BBB.to_owned()]),
            held: HashSet::from([SINTEL.to_owned(), BBB.to_owned()]),
            ..State::default()
        };
        FakeBt(Mutex::new(st))
    }

    pub(crate) fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        f(&mut self.0.lock().unwrap())
    }

    pub(crate) fn last(&self) -> String {
        self.with(|s| s.reqs.last().cloned().unwrap_or_default())
    }

    pub(crate) fn req(&self, i: usize) -> String {
        self.with(|s| s.reqs[i].clone())
    }

    pub(crate) fn changed(&self) -> Vec<String> {
        self.with(|s| s.changes.clone())
    }

    fn status(st: &State, id: &str) -> String {
        let name = match id {
            SINTEL => "Sintel",
            BBB => "Big Buck Bunny",
            _ => "New",
        };
        let paused = st.paused.contains(id);
        let state = if paused { "paused" } else { "downloading" };
        let tmp = if st.temp.contains(id) {
            r#", "temporary": true"#
        } else {
            ""
        };
        format!(
            r#"{{"id": "{id}", "name": "{name}", "state": "{state}", "paused": {paused}, "magnet": "magnet:?xt=urn:btih:{id}&tr=https%3A%2F%2Ftracker.example%2F{PASSKEY}%2Fannounce", "dir": "/dl", "size": 1000, "wanted": 1000,
"completed": 400, "uploaded": 1500, "download_rate": 100, "upload_rate": 5, "peers": 3, "seeders": 1, "queue_position": 0, "pieces": 10, "pieces_have": 4,
"category": "films"{tmp}}}"#
        )
    }

    /// The answer to a request of the `/bittorrent` endpoints; `None` for another path.
    pub(crate) fn answer(
        &self,
        method: &str,
        path: &str,
        q: &str,
        body: &str,
        user: &str,
    ) -> Option<ApiAnswer> {
        if !path.starts_with("/bittorrent/") {
            return None;
        }
        let mut st = self.0.lock().unwrap();
        let target = if q.is_empty() {
            path.to_owned()
        } else {
            format!("{path}?{q}")
        };
        st.reqs
            .push(format!("{method} {target} {user} {body}").trim().to_owned());
        if method != "GET" {
            st.changes
                .push(format!("{method} {path} {user} {body}").trim().to_owned());
        }
        if st.down {
            return Some(answer(
                404,
                r#"{"error": "the bittorrent.client role does not run here"}"#,
            ));
        }
        if let Some(n) = st.fail.get(&format!("{method} {path}")) {
            return Some(answer(*n, r#"{"error": "scripted failure"}"#));
        }
        let rest = path.strip_prefix("/bittorrent/torrents/");
        let id = rest.map(|r| r.split('/').next().unwrap_or_default().to_owned());
        if let Some(id) = &id {
            if !st.held.contains(id) {
                return Some(answer(404, r#"{"error": "bittorrent: no such torrent"}"#));
            }
            if method == "POST" {
                if body.contains(r#""pause""#) {
                    st.paused.insert(id.clone());
                } else {
                    st.paused.remove(id);
                }
            }
        }
        let sub = rest.and_then(|r| r.split_once('/')).map(|(_, s)| s);
        let a = match (method, path, sub) {
            ("GET", "/bittorrent/torrents", _) => answer(
                200,
                &format!(
                    r#"{{"torrents": [{}, {}], "total": 2, "offset": 0}}"#,
                    Self::status(&st, SINTEL),
                    Self::status(&st, BBB)
                ),
            ),
            ("POST", "/bittorrent/torrents", _) => {
                st.held.insert(NEW.to_owned());
                answer(201, &Self::status(&st, NEW))
            }
            ("GET", _, Some("peers")) => {
                let p = r#"{"addr": "203.0.113.7:51413", "id": "2d4642303030312d", "client": "Transmission 4.0", "seed": true, "download_rate": 10}"#;
                answer(200, &format!(r#"{{"peers": [{}]}}"#, vec![p; 60].join(",")))
            }
            ("GET", _, Some("trackers")) if st.old_trackers => answer(
                200,
                &format!(
                    r#"{{"trackers": [{{"url": "https://tracker.example/{PASSKEY}/announce", "tier": 0}}, {{"url": "udp://open.example:1337", "tier": 1}},
{{"url": "::bad", "tier": 2}}], "web_seeds": ["https://u:p@seed.example/files/sintel.mkv?token={PASSKEY}"]}}"#
                ),
            ),
            ("GET", _, Some("trackers")) => answer(
                200,
                &format!(
                    r#"{{"trackers": [
{{"url": "https://tracker.example/{PASSKEY}/announce", "tier": 0, "updating": false, "last_announce": "2026-11-09T10:00:00Z",
 "error": "Get \"https://tracker.example/{PASSKEY}/announce?info_hash=x&passkey={PASSKEY}\": dial tcp: connection refused", "fails": 3,
 "interval": 0, "min_interval": 0, "peers": 0, "seeders": -1, "leechers": -1, "downloaded": -1,
 "v2": {{"updating": false, "error": "tracker refused: unregistered torrent {PASSKEY}", "refused": true, "fails": 1, "seeders": -1, "leechers": -1, "downloaded": -1}}}},
{{"url": "udp://open.example:1337", "tier": 1, "updating": false, "last_announce": "2026-11-09T10:00:00Z", "next_announce": "2026-11-09T10:30:00Z",
 "warning": "be nice", "fails": 0, "interval": 1800, "min_interval": 60, "peers": 12, "seeders": 40, "leechers": 7, "downloaded": 900}},
{{"url": "::bad", "tier": 2, "fails": 0, "seeders": -1, "leechers": -1, "downloaded": -1}}],
"sources": [{{"source": "tracker", "enabled": true, "candidates": 12, "connected": 3}}, {{"source": "dht", "enabled": false, "candidates": 0, "connected": 0}}],
"web_seeds": [{{"url": "https://u:p@seed.example/files/sintel.mkv?token={PASSKEY}", "active": 0, "fails": 2, "dropped": false,
 "error": "GET https://seed.example/files/sintel.mkv?token={PASSKEY}: 404 Not Found", "next_try": "2026-11-09T10:01:00Z"}}]}}"#
                ),
            ),
            ("GET", _, None) if id.is_some() => {
                let id = id.unwrap_or_default();
                let files = vec![
                    r#"{"index": 1, "path": "f", "length": 10, "completed": 5, "priority": 4}"#;
                    120
                ];
                let s = Self::status(&st, &id);
                let s = s.strip_suffix('}').unwrap_or(&s);
                answer(200, &format!(r#"{s}, "files": [{}]}}"#, files.join(",")))
            }
            (_, _, None) if id.is_some() => {
                let id = id.unwrap_or_default();
                answer(200, &Self::status(&st, &id))
            }
            ("GET", "/bittorrent/alt_speed", _) => answer(
                200,
                r#"{"mode": "auto", "configured": true, "active": false, "upload_rate": 0, "download_rate": 0}"#,
            ),
            ("GET", "/bittorrent/tracker/stats", _) => answer(
                200,
                r#"{"torrents": 2, "peers": 9, "announces": 40, "scrapes": 3, "refused": {"unregistered": 1, "passkey": 2, "access": 0}, "private": true, "allowed": 2}"#,
            ),
            ("GET", "/bittorrent/tracker/torrents", _) => answer(
                200,
                &format!(
                    r#"{{"torrents": [{{"info_hash": "{SINTEL}", "seeders": 3, "leechers": 2, "completed": 7, "tracked": true}}], "total": 2, "offset": 0}}"#
                ),
            ),
            ("GET", "/bittorrent/rss", _) => answer(
                200,
                &format!(
                    r#"{{"configured": true, "feeds": [{{"name": "shows", "url": "https://rss.example/feeds/{PASSKEY}/shows.xml", "enabled": true,
"interval": 900000000000, "last_result": "ok", "seen": 3, "added": 1}}], "rules": [{{"name": "s", "enabled": true, "category": "films", "added": 1}}]}}"#
                ),
            ),
            ("GET", "/bittorrent/rss/items", _) => answer(
                200,
                &format!(
                    r#"{{"items": [{{"feed": "shows", "key": "https://rss.example/dl/{PASSKEY}", "title": "Show S01E01", "outcome": "added", "rule": "s",
"torrent": "{SINTEL}"}}], "total": 3}}"#
                ),
            ),
            _ => answer(404, r#"{"error": "there is no such endpoint"}"#),
        };
        Some(a)
    }
}
