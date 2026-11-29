//! fit's `media_fixture_test.go`: the Admin API's media endpoints over a fixed library, three
//! items, the channel tv/films playing films/bbb and the policy site's sessions; changes are
//! recorded, never made.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::too_many_lines,
    unreachable_pub
)]

use std::collections::HashMap;
use std::sync::Mutex;

use akit_config::value::{Value, parse};

use super::propose::ItemUsage;
use crate::ApiAnswer;
use crate::json::{self, Obj, quoted};
use crate::testkit::answer;

/// The secrets of the fixture, which no request to a model may carry: the library's and the
/// policy's secrets and a push target's stream key in the config, the viewers' subjects (unless
/// the settings send them), and a signed playback URL an item's error quotes.
pub(crate) const LIB_SECRET: &str = "LIBSECRET-0123456789abcdef";
pub(crate) const AUTH_SECRET: &str = "AUTHSECRET-0123456789abcdef";
pub(crate) const STREAM_KEY: &str = "STREAMKEY-abcd-efgh-ijkl";
pub(crate) const SIG: &str = "Zm9vYmFyYmF6cXV4cXV1eA";
pub(crate) const ALICE: &str = "alice@example.com";
pub(crate) const BOB: &str = "bob@example.com";

fn signed_url() -> String {
    format!(
        "https://cdn.example.com/vod/films/films/broken/index.m3u8?exp=1762387200&sid=s9&sub=alice%40example.com&sig={SIG}"
    )
}

/// The config of a site with a fixed library: films, played on demand by the route vod under
/// the policy site, and as the channel tv/films, which pushes to an outside server.
pub(crate) fn base() -> String {
    format!(
        r#"{{"listeners": [{{"name": "web", "address": "127.0.0.1:0"}}],
"upstreams": [{{"name": "app", "addresses": ["10.0.0.7:9000"]}}],
"media_library": [{{"name": "films", "roots": ["/srv/media/films"], "secret": "{LIB_SECRET}"}}],
"media_auth": [{{"name": "site", "secret": "{AUTH_SECRET}", "url_signing": {{"ttl": "2m", "max_sessions": 2}}}}],
"streaming": {{"channels": [{{"name": "tv/films", "library": "films", "items": ["films/bbb", "films/news"],
  "push": [{{"name": "yt", "url": "rtmp://a.rtmp.youtube.com/live2/{STREAM_KEY}"}}]}}]}},
"routes": [{{"name": "vod", "match": {{"path": ["/vod/*"]}}, "handler": {{"module": "vod", "params": {{"library": "films", "auth": "site"}}}}}}],
"admin": {{"address": "127.0.0.1:2019"}}}}"#
    )
}

#[derive(Clone)]
pub(crate) struct Session {
    subject: String,
    id: String,
    resource: String,
    address: String,
    start: String,
    last: String,
    ended: bool,
}

impl Session {
    fn json(&self) -> String {
        let o = Obj::new()
            .str("subject", &self.subject)
            .str("id", &self.id)
            .str("resource", &self.resource)
            .str("address", &self.address)
            .str("start", &self.start)
            .str("last", &self.last);
        if self.ended {
            o.bool("ended", true).end()
        } else {
            o.end()
        }
    }
}

#[derive(Default)]
pub(crate) struct State {
    /// Method, path and the console's user of each change.
    pub(crate) changes: Vec<String>,
    pub(crate) bodies: Vec<String>,
    usage: HashMap<String, ItemUsage>,
    sessions: Vec<Session>,
    ended: HashMap<String, bool>,
    /// These requests, "METHOD /path", answer the status.
    fail: HashMap<String, u16>,
    /// `GET /media/auth` answers no policy.
    pub(crate) no_policies: bool,
    /// The policy inline signs URLs too.
    pub(crate) two_signing: bool,
}

/// The endpoints' stand-in.
pub(crate) struct FakeMedia(pub(crate) Mutex<State>);

fn usage(channels: &[&str], playing: &[&str], sessions: u64, in_use: bool) -> ItemUsage {
    ItemUsage {
        channels: channels.iter().map(|s| (*s).to_owned()).collect(),
        playing: playing.iter().map(|s| (*s).to_owned()).collect(),
        sessions,
        counted: true,
        in_use,
    }
}

fn session(
    subject: &str,
    id: &str,
    resource: &str,
    address: &str,
    start: &str,
    last: &str,
) -> Session {
    Session {
        subject: subject.into(),
        id: id.into(),
        resource: resource.into(),
        address: address.into(),
        start: start.into(),
        last: last.into(),
        ended: false,
    }
}

fn item(id: &str) -> Option<String> {
    Some(match id {
        "films/bbb" => r#"{"id": "films/bbb", "title": "Big Buck Bunny", "root": "/srv/media/films", "path": "films/bbb.mp4", "duration": 596,
  "renditions": [{"path": "films/bbb.mp4", "name": "", "width": 1920, "height": 1080, "tracks": [{"codec": "h264"}, {"codec": "aac"}]}],
  "subtitles": [{"path": "films/bbb.en.vtt", "language": "en", "format": "vtt"}]}"#.to_owned(),
        "films/news" => r#"{"id": "films/news", "title": "News", "root": "/srv/media/films", "path": "films/news.mp4", "duration": 600,
  "renditions": [{"path": "films/news.mp4", "width": 1280, "height": 720, "tracks": [{"codec": "h264"}, {"codec": "aac"}]}]}"#.to_owned(),
        "films/broken" => format!(
            r#"{{"id": "films/broken", "title": "Broken", "root": "/srv/media/films", "path": "films/broken.mp4",
  "error": "mp4: the file is fragmented (moof before moov); fetched as {}", "renditions": []}}"#,
            signed_url()
        ),
        _ => return None,
    })
}

const CHANNEL: &str = r#"{"name": "tv/films", "library": "films", "state": "playing", "order": "sequence", "loop": true, "items": 2,
  "now": {"item": "films/bbb", "title": "Big Buck Bunny", "from": "list", "duration": 596, "position": 42.5},
  "next": {"item": "films/news", "title": "News", "from": "list", "duration": 600},
  "played": 12, "failed": 1, "underruns": 3,
  "push": [{"name": "yt", "stream": "tv/films", "channel": "tv/films", "protocol": "rtmp", "url": "rtmp://a.rtmp.youtube.com/live2", "state": "retrying",
    "error": "publish refused: NetStream.Publish.BadName", "retry_in": 8, "connects": 0, "failures": 9, "bytes": 0, "bitrate": 0}]}"#;

fn query(q: &str, k: &str) -> String {
    q.split('&')
        .find_map(|kv| kv.strip_prefix(&format!("{k}=")))
        .and_then(akio_http::message::percent_decode)
        .map(|s| s.replace('+', " "))
        .unwrap_or_default()
}

impl FakeMedia {
    pub(crate) fn new() -> FakeMedia {
        let mut st = State::default();
        st.usage.insert(
            "films/bbb".into(),
            usage(&["tv/films"], &["tv/films"], 2, true),
        );
        st.usage
            .insert("films/news".into(), usage(&["tv/films"], &[], 0, true));
        st.usage
            .insert("films/broken".into(), usage(&[], &[], 0, false));
        st.sessions = vec![
            session(
                ALICE,
                "s1",
                "/vod/films/films/bbb/",
                "203.0.113.7",
                "2026-11-06T10:00:00Z",
                "2026-11-06T10:05:00Z",
            ),
            session(
                ALICE,
                "s2",
                "/vod/films/films/news/",
                "203.0.113.8",
                "2026-11-06T10:01:00Z",
                "2026-11-06T10:05:00Z",
            ),
            session(
                BOB,
                "s3",
                "/vod/films/films/bbb/",
                "198.51.100.4",
                "2026-11-06T10:02:00Z",
                "2026-11-06T10:05:00Z",
            ),
            Session {
                ended: true,
                ..session(
                    "carol",
                    "s4",
                    "/vod/films/films/bbb/",
                    "198.51.100.9",
                    "2026-11-06T09:00:00Z",
                    "2026-11-06T09:05:00Z",
                )
            },
        ];
        FakeMedia(Mutex::new(st))
    }

    pub(crate) fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> R {
        f(&mut self.0.lock().unwrap())
    }

    pub(crate) fn changed(&self) -> Vec<String> {
        self.with(|s| s.changes.clone())
    }

    pub(crate) fn last_body(&self) -> String {
        self.with(|s| s.bodies.last().cloned().unwrap_or_default())
    }

    pub(crate) fn fail_with(&self, req: &str, status: u16) {
        self.with(|s| s.fail.insert(req.to_owned(), status));
    }

    pub(crate) fn set_usage(&self, id: &str, u: ItemUsage) {
        self.with(|s| s.usage.insert(id.to_owned(), u));
    }

    /// The answer to a request of the media endpoints; `None` for another path.
    pub(crate) fn answer(
        &self,
        method: &str,
        path: &str,
        q: &str,
        body: &str,
        user: &str,
    ) -> Option<ApiAnswer> {
        if !(path.starts_with("/media/") || path == "/media" || path.starts_with("/streaming/")) {
            return None;
        }
        let mut st = self.0.lock().unwrap();
        let failed = match st.fail.get(&format!("{method} {path}")) {
            Some(409) => Some(answer(
                409,
                r#"{"error": "the item is in use", "usage": {"channels": ["tv/late"], "in_use": true}}"#,
            )),
            Some(n) => Some(answer(*n, r#"{"error": "scripted failure"}"#)),
            None => None,
        };
        let change = |st: &mut State| {
            st.changes.push(format!("{method} {path} {user}"));
            st.bodies.push(body.to_owned());
        };
        if let Some(rest) = path.strip_prefix("/media/library") {
            if rest.is_empty() {
                if let Some(f) = failed {
                    return Some(f);
                }
                return Some(answer(
                    200,
                    r#"{"libraries": [{"name": "films", "roots": ["/srv/media/films"], "status": {"scans": 3}, "items": 3, "errors": 1, "problems": 1, "bytes": 123456789,
  "pool": {"queued": 0, "busy": 1, "refused": 0, "expired": 2}}]}"#,
                ));
            }
            let rest = rest.trim_start_matches('/');
            let (name, more) = rest.split_once('/').unwrap_or((rest, ""));
            if name != "films" {
                return Some(answer(
                    404,
                    &format!(
                        r#"{{"error": {}}}"#,
                        quoted(&format!("no media library named {name:?} runs here"))
                    ),
                ));
            }
            if let Some(id) = more.strip_prefix("items/") {
                return Some(match item(id) {
                    Some(it) => answer(200, &it),
                    None => answer(
                        404,
                        &format!(
                            r#"{{"error": {}}}"#,
                            quoted(&format!("no item {id:?} in the library"))
                        ),
                    ),
                });
            }
            if let Some(f) = failed {
                return Some(f);
            }
            return Some(match (method, more) {
                ("GET", "") => {
                    let ids: &[&str] = if query(q, "error") == "true" {
                        &["films/broken"]
                    } else {
                        &["films/bbb", "films/broken", "films/news"]
                    };
                    let limit: usize = query(q, "limit").parse().unwrap_or(0);
                    let page: Vec<String> = ids
                        .iter()
                        .take(if limit > 0 { limit } else { usize::MAX })
                        .map(|id| item(id).unwrap())
                        .collect();
                    answer(
                        200,
                        &format!(
                            r#"{{"name": "films", "items": 3, "errors": 1, "problem_list": [{{"path": "films/old.json", "error": "an unknown field"}}],
  "matched": {}, "offset": 0, "limit": {limit}, "page": [{}]}}"#,
                            ids.len(),
                            page.join(",")
                        ),
                    )
                }
                ("GET", "usage") => {
                    let id = query(q, "item");
                    match st.usage.get(&id) {
                        None => answer(404, r#"{"error": "medialib: no such item"}"#),
                        Some(u) => answer(
                            200,
                            &Obj::new()
                                .str("library", "films")
                                .str("item", &id)
                                .raw("channels", &json::strings(&u.channels))
                                .raw("playing", &json::strings(&u.playing))
                                .num("sessions", u.sessions)
                                .bool("sessions_counted", u.counted)
                                .bool("in_use", u.in_use)
                                .end(),
                        ),
                    }
                }
                ("GET", "sidecar") => {
                    if query(q, "item") == "films/news" {
                        answer(
                            200,
                            r#"{"exists": true, "path": "films/news.json", "modified": "2026-11-01T00:00:00Z", "sidecar": {"id": "films/news", "title": "News"}, "files": ["news.mp4"]}"#,
                        )
                    } else {
                        answer(
                            200,
                            r#"{"exists": false, "path": "films/bbb.json", "sidecar": {"title": "Big Buck Bunny", "renditions": [{"file": "bbb.mp4"}]}, "files": ["bbb.mp4", "bbb.en.vtt"]}"#,
                        )
                    }
                }
                ("POST", op @ ("rename" | "move" | "delete")) => {
                    change(&mut st);
                    let v = parse(body).unwrap_or(Value::Null);
                    let id = json::str_of(&v, "item").to_owned();
                    let force = matches!(v.get("force"), Some(Value::Bool(true)));
                    let u = st.usage.get(&id).cloned().unwrap_or_default();
                    if u.in_use && !force {
                        answer(
                            409,
                            r#"{"error": "the item is in use", "usage": {"in_use": true}}"#,
                        )
                    } else {
                        answer(
                            200,
                            &format!(
                                r#"{{"op": "{op}", "item": {}, "files": [{{"from": "films/x.mp4"}}]}}"#,
                                quoted(&id)
                            ),
                        )
                    }
                }
                ("PUT", "sidecar") => {
                    change(&mut st);
                    answer(
                        200,
                        r#"{"op": "sidecar", "files": [{"to": "films/bbb.json"}]}"#,
                    )
                }
                ("POST", "rescan") => {
                    change(&mut st);
                    answer(202, r#"{"queued": true, "status": {"scanning": true}}"#)
                }
                _ => answer(404, r#"{"error": "no such endpoint"}"#),
            });
        }
        if path == "/media/auth" {
            if let Some(f) = failed {
                return Some(f);
            }
            if st.no_policies {
                return Some(answer(200, r#"{"policies": []}"#));
            }
            return Some(answer(
                200,
                &format!(
                    r#"{{"policies": [{{"name": "site", "url_signing": true, "settings": {{"ttl": "2m0s", "play_grace": "30m0s", "session_idle": "2m0s", "max_sessions": 2, "on_limit": "refuse"}},
  "keys": [{{"name": "k1", "default": true, "file": true}}, {{"name": "k0", "file": false}}], "sessions": 3, "subjects": 2,
  "refusals": {{"expired": 4, "signature": 1, "address": 0, "referer": 0, "origin": 0, "session_limit": 7, "session_ended": 0}},
  "token_routes": [{{"route": "tokens", "url_base": "https://cdn.example.com", "url_prefixes": ["/vod/films/"], "max_ttl": "1h0m0s"}}]}},
 {{"name": "staff", "url_signing": false, "keys": [{{"name": "", "default": true, "file": true}}], "sessions": 0, "subjects": 0, "refusals": {{}}, "token_routes": []}},
 {{"name": "inline", "url_signing": {}, "keys": [{{"name": "", "default": true, "file": false}}], "sessions": 0, "subjects": 0, "refusals": {{}}, "token_routes": []}}]}}"#,
                    st.two_signing
                ),
            ));
        }
        if let Some(rest) = path.strip_prefix("/media/auth/") {
            let (policy, sub) = rest.split_once('/').unwrap_or((rest, ""));
            if sub == "sessions" && policy != "site" {
                return Some(answer(404, r#"{"error": "no media_auth policy"}"#));
            }
            if let Some(f) = failed {
                return Some(f);
            }
            return Some(match sub {
                "sessions" => {
                    let offset: usize = query(q, "offset").parse().unwrap_or(0);
                    let limit: usize = query(q, "limit").parse().unwrap_or(0);
                    let (subject, resource) = (query(q, "subject"), query(q, "resource"));
                    let all: Vec<Session> = st
                        .sessions
                        .iter()
                        .filter(|s| {
                            (subject.is_empty() || s.subject == subject)
                                && s.resource.starts_with(&resource)
                        })
                        .map(|s| Session {
                            ended: s.ended || st.ended.get(&s.id).copied().unwrap_or(false),
                            ..s.clone()
                        })
                        .collect();
                    let page: Vec<String> = all
                        .iter()
                        .skip(offset)
                        .take(if limit == 0 { usize::MAX } else { limit })
                        .map(Session::json)
                        .collect();
                    answer(
                        200,
                        &format!(
                            r#"{{"total":{n},"matched":{n},"offset":{offset},"limit":{limit},"max_sessions":2,"page":[{}],"subjects":[{{"subject":{},"sessions":2}}]}}"#,
                            page.join(","),
                            quoted(ALICE),
                            n = all.len()
                        ),
                    )
                }
                "sessions/end" => {
                    change(&mut st);
                    let v = parse(body).unwrap_or(Value::Null);
                    let id = json::str_of(&v, "id").to_owned();
                    let gone = st.ended.insert(id, true).unwrap_or(false);
                    if gone {
                        answer(
                            404,
                            r#"{"error": "the policy has no such session playing"}"#,
                        )
                    } else {
                        answer(200, r#"{"ended": true}"#)
                    }
                }
                "rotate" => {
                    change(&mut st);
                    let v = parse(body).unwrap_or(Value::Null);
                    answer(
                        200,
                        &format!(
                            r#"{{"rotated": [{}], "since": 1762387200}}"#,
                            quoted(json::str_of(&v, "key"))
                        ),
                    )
                }
                _ => answer(404, r#"{"error": "no such endpoint"}"#),
            });
        }
        if path == "/media/stats" {
            return Some(answer(
                200,
                r#"{"time": 1, "libraries": [{"name": "films", "items": 3, "errors": 1, "pool": {"busy": 1, "expired": 2}}],
  "vod": [{"library": "films", "requests": 900, "bytes": 1000000, "cache": {"entries": 10, "hits": 50, "misses": 450}}],
  "policies": [{"name": "site", "sessions": 3, "refusals": {"session_limit": 7}, "resources": [{"resource": "/vod/films/films/bbb/", "sessions": 2}]}]}"#,
            ));
        }
        if path == "/streaming/channels" {
            if let Some(f) = failed {
                return Some(f);
            }
            return Some(answer(200, &format!(r#"{{"channels": [{CHANNEL}]}}"#)));
        }
        if let Some(name) = path.strip_prefix("/streaming/channels/") {
            if name != "tv/films" {
                return Some(answer(
                    404,
                    &format!(
                        r#"{{"error": {}}}"#,
                        quoted(&format!("no channel named {name:?}"))
                    ),
                ));
            }
            return Some(answer(200, CHANNEL));
        }
        if path == "/streaming/push" {
            return Some(answer(
                200,
                r#"{"push": [{"name": "yt", "stream": "tv/films", "channel": "tv/films", "state": "retrying"},
  {"name": "live/cam#1", "stream": "live/cam", "protocol": "rtmp", "url": "rtmp://cdn.example.net/live", "state": "connected", "bytes": 1000}]}"#,
            ));
        }
        None
    }
}
