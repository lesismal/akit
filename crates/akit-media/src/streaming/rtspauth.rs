//! RTSP's requests checked against the listener's policy (fit's `streaming/rtspauth.go`), in
//! akio-media's request hook (`RtspConfig::on_request`, akio A264), on the connection's I/O
//! thread, without waiting: DESCRIBE needs play on the stream, ANNOUNCE publish; PLAY and RECORD
//! play and publish on the stream of the connection's session, which the server plays or records
//! whatever their URL says; a SETUP without a session play on its stream, and one with a session,
//! which only adds a track to it, play or publish on the session's. The rest belong to a session
//! those began, or reveal nothing. Credentials are the Authorization header's, Digest (RFC 2617
//! with MD5, as RTSP 1.0 clients speak it) or Basic, or else a token, or user and pass, in the
//! URL's query. Its nonces carry their time and a MAC of it, so that any connection checks any
//! nonce with nothing kept.

use std::time::{SystemTime, UNIX_EPOCH};

use akio_crypto::hash::{Md5, Sha256};
use akio_crypto::mac::Hmac;
use akio_media::rtsp::{RequestInfo, Response};

use super::{RTSP, Shared};
use akit_config::media::MediaAction as Action;

use crate::auth::{Credentials, Refusal};

/// How long a Digest nonce is good for; a client with an older one is told it is stale.
const NONCE_LIFETIME: u64 = 5 * 60;
/// A nonce's time may be ahead of the clock by less than this.
const NONCE_AHEAD: u64 = 60;
/// The most parameters of credentials read.
const MAX_AUTH_PARAMS: usize = 16;

/// A listener's checker: its realm, the schemes it offers and its nonces' key.
#[derive(Debug)]
pub(crate) struct RtspAuth {
    realm: String,
    digest: bool,
    basic: bool,
    secret: [u8; 32],
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| {
            s.get(i..i.saturating_add(2))
                .and_then(|p| u8::from_str_radix(p, 16).ok())
        })
        .collect()
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Constant time over equal lengths.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

impl RtspAuth {
    /// The checker of a listener offering `methods` (`digest`, `basic`) in `realm`.
    pub(crate) fn new(realm: &str, methods: &[&str]) -> RtspAuth {
        let mut secret = [0u8; 32];
        if akio_crypto::rand::fill_random(&mut secret).is_err() {
            // No randomness from the system: a key of the time and the process; a nonce is only
            // as good as it, and the policy's check of the password still stands.
            let seed = format!("{:?}:{}", SystemTime::now(), std::process::id());
            secret = Sha256::digest(seed.as_bytes());
        }
        RtspAuth {
            realm: realm.to_owned(),
            digest: methods.contains(&"digest"),
            basic: methods.contains(&"basic"),
            secret,
        }
    }

    /// The hook: `None` lets the server go on; a response answers the request instead.
    pub(crate) fn on_request(&self, s: &Shared, req: &RequestInfo<'_>) -> Option<Response> {
        if !matches!(
            req.method,
            "DESCRIBE" | "PLAY" | "ANNOUNCE" | "RECORD" | "SETUP"
        ) {
            return None;
        }
        let (enabled, password_of) = s.rtsp_policy();
        if !enabled {
            return None;
        }
        let (path, query) = req.path_and_query();
        let now = now_secs();
        let creds = match req.header("Authorization") {
            Some(authz) => match self.verify(&password_of, req.method, req.uri, authz, now) {
                Ok(c) => c,
                Err(stale) => {
                    s.count_refused(RTSP, 401);
                    return Some(self.challenge(now, stale));
                }
            },
            None => Credentials::from_query(&query),
        };
        let check = |a: Action, stream: &str| match s.check(RTSP, a, stream, &creds) {
            Ok(()) => None,
            Err(r) => Some(self.refuse(now, r)),
        };
        let session = req.session_path;
        match req.method {
            "DESCRIBE" => return check(Action::Play, &path),
            "ANNOUNCE" => return check(Action::Publish, &path),
            "PLAY" => return check(Action::Play, session.unwrap_or(stream_of(&path))),
            "RECORD" => return check(Action::Publish, session.unwrap_or(stream_of(&path))),
            _ => {}
        }
        // SETUP. The first makes a session that plays the stream it names.
        let Some(session) = session else {
            return check(Action::Play, stream_of(&path));
        };
        // Later ones add a track to the session's stream, whatever they name: a player's, which
        // its first SETUP let in, or a publisher's, which its ANNOUNCE let in; the PLAY or RECORD
        // after them is checked for what it does.
        let play = s.check_quiet(RTSP, Action::Play, session, &creds);
        if play.is_ok() {
            return None;
        }
        let err = match s.check_quiet(RTSP, Action::Publish, session, &creds) {
            Ok(()) => return None,
            Err(Refusal::Pending) => Refusal::Pending,
            Err(_) => play.err().unwrap_or(Refusal::Forbidden),
        };
        s.count_refused(RTSP, err.status());
        Some(self.refuse(now, err))
    }

    /// The answer to a request the policy refused with `r`.
    fn refuse(&self, now: u64, r: Refusal) -> Response {
        match r.status() {
            401 => self.challenge(now, false),
            403 => Response::new(403),
            _ => Response::new(503).header("Retry-After", "1"),
        }
    }

    /// A 401 with the challenges the listener offers.
    fn challenge(&self, now: u64, stale: bool) -> Response {
        let mut resp = Response::new(401);
        if self.digest {
            let mut v = format!(
                "Digest realm=\"{}\", nonce=\"{}\", algorithm=MD5",
                self.realm,
                self.nonce(now)
            );
            if stale {
                v.push_str(", stale=TRUE");
            }
            resp = resp.header("WWW-Authenticate", v);
        }
        if self.basic {
            resp = resp.header(
                "WWW-Authenticate",
                format!("Basic realm=\"{}\"", self.realm),
            );
        }
        resp
    }

    fn nonce(&self, now: u64) -> String {
        let b = now.to_be_bytes();
        format!("{}{}", hex(&b), self.mac(&b))
    }

    fn mac(&self, b: &[u8]) -> String {
        let m = Hmac::<Sha256>::mac(&self.secret, b);
        hex(m.get(..12).unwrap_or(&[]))
    }

    /// Whether `nonce` is one of the listener's, and whether it is still fresh.
    fn nonce_valid(&self, nonce: &str, now: u64) -> (bool, bool) {
        if nonce.len() != 16 + 24 {
            return (false, false);
        }
        let (t, m) = nonce.split_at(16);
        let Some(b) = unhex(t) else {
            return (false, false);
        };
        if !same(self.mac(&b).as_bytes(), m.as_bytes()) {
            return (false, false);
        }
        let at = <[u8; 8]>::try_from(b.as_slice()).map_or(0, u64::from_be_bytes);
        let fresh =
            now.saturating_sub(at) <= NONCE_LIFETIME && at.saturating_sub(now) < NONCE_AHEAD;
        (true, fresh)
    }

    /// Reads the Authorization value of a request for `uri`: Basic gives its user and password
    /// to the policy as they are; Digest is checked against the plaintext password of its user,
    /// and must be for `uri`, so that one captured is not replayed on another stream. `Err` for
    /// credentials that are not right, or of a scheme not offered, with whether a Digest would be
    /// right but for an expired nonce.
    fn verify(
        &self,
        password_of: &dyn Fn(&str) -> Option<String>,
        method: &str,
        uri: &str,
        authz: &str,
        now: u64,
    ) -> Result<Credentials, bool> {
        let authz = authz.trim();
        let (scheme, rest) = authz.split_once(' ').unwrap_or((authz, ""));
        if scheme.eq_ignore_ascii_case("Basic") && self.basic {
            let b = akio_crypto::base64::STANDARD
                .decode(rest.trim())
                .map_err(|_| false)?;
            let s = String::from_utf8(b).map_err(|_| false)?;
            let (u, pw) = s.split_once(':').ok_or(false)?;
            if u.is_empty() {
                return Err(false);
            }
            return Ok(Credentials {
                user: u.to_owned(),
                password: pw.to_owned(),
                ..Credentials::default()
            });
        }
        if !(scheme.eq_ignore_ascii_case("Digest") && self.digest) {
            return Err(false);
        }
        let p = parse_auth_params(rest);
        let get = |k: &str| {
            p.iter()
                .find(|(n, _)| n == k)
                .map_or("", |(_, v)| v.as_str())
        };
        let user = get("username");
        let (ours, fresh) = self.nonce_valid(get("nonce"), now);
        if !ours || get("realm") != self.realm || user.is_empty() || !same_uri(get("uri"), uri) {
            return Err(false);
        }
        let alg = get("algorithm");
        if !alg.is_empty() && !alg.eq_ignore_ascii_case("MD5") {
            return Err(false);
        }
        let pw = password_of(user).ok_or(false)?;
        let want = digest_response(
            user,
            &self.realm,
            &pw,
            method,
            get("uri"),
            get("nonce"),
            get("qop"),
            get("nc"),
            get("cnonce"),
        );
        if !same(
            get("response").to_ascii_lowercase().as_bytes(),
            want.as_bytes(),
        ) {
            return Err(false);
        }
        if !fresh {
            return Err(true);
        }
        Ok(Credentials {
            user: user.to_owned(),
            password: pw,
            ..Credentials::default()
        })
    }
}

/// The stream of a path a SETUP, PLAY or RECORD names: the path without the track's control
/// segment (`trackID=N`, `streamid=N`, `track=N`) akio-media gives its tracks.
fn stream_of(path: &str) -> &str {
    let (head, last) = path.rsplit_once('/').unwrap_or(("", path));
    let control = ["trackID=", "streamid=", "track="].iter().any(|c| {
        last.strip_prefix(c)
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    });
    if control { head } else { path }
}

/// Whether the uri of Digest credentials names the Request-URI `req`: the same string, or the
/// same path and query with one of them absolute (RFC 7616 section 3.4.6).
fn same_uri(uri: &str, req: &str) -> bool {
    uri == req || (!uri.is_empty() && path_query(uri) == path_query(req))
}

/// What follows the authority of an absolute rtsp, rtsps or rtspu URL, `/` if nothing does, and
/// any other uri as it is.
fn path_query(uri: &str) -> String {
    let Some((scheme, rest)) = uri.split_once("://") else {
        return uri.to_owned();
    };
    if !["rtsp", "rtsps", "rtspu"]
        .iter()
        .any(|s| scheme.eq_ignore_ascii_case(s))
    {
        return uri.to_owned();
    }
    match rest.find(['/', '?']) {
        Some(i) if rest.as_bytes().get(i) == Some(&b'?') => {
            format!("/{}", rest.get(i..).unwrap_or(""))
        }
        Some(i) => rest.get(i..).unwrap_or("/").to_owned(),
        None => "/".to_owned(),
    }
}

fn md5_hex(s: &str) -> String {
    hex(&Md5::digest(s.as_bytes()))
}

/// The response of RFC 2617 section 3.2.2.1 with MD5: without qop as RFC 2069 has it, or with
/// qop=auth.
#[allow(clippy::too_many_arguments)]
fn digest_response(
    user: &str,
    realm: &str,
    password: &str,
    method: &str,
    uri: &str,
    nonce: &str,
    qop: &str,
    nc: &str,
    cnonce: &str,
) -> String {
    let ha1 = md5_hex(&format!("{user}:{realm}:{password}"));
    let ha2 = md5_hex(&format!("{method}:{uri}"));
    if qop.is_empty() {
        md5_hex(&format!("{ha1}:{nonce}:{ha2}"))
    } else {
        md5_hex(&format!("{ha1}:{nonce}:{nc}:{cnonce}:{qop}:{ha2}"))
    }
}

/// The comma-separated `name=value` parameters of credentials, values quoted or not, names in
/// lower case; at most [`MAX_AUTH_PARAMS`].
fn parse_auth_params(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut s = s.trim();
    while !s.is_empty() && out.len() < MAX_AUTH_PARAMS {
        let Some(eq) = s.find('=') else { break };
        let name = s.get(..eq).unwrap_or("").trim().to_ascii_lowercase();
        s = s.get(eq.saturating_add(1)..).unwrap_or("").trim_start();
        let value;
        if let Some(q) = s.strip_prefix('"') {
            let mut v = String::new();
            let mut chars = q.char_indices();
            let mut end = q.len();
            while let Some((i, c)) = chars.next() {
                match c {
                    '"' => {
                        end = i.saturating_add(1);
                        break;
                    }
                    '\\' => {
                        if let Some((_, n)) = chars.next() {
                            v.push(n);
                        }
                    }
                    c => v.push(c),
                }
            }
            value = v;
            s = q.get(end..).unwrap_or("");
        } else {
            let end = s.find(',').unwrap_or(s.len());
            value = s.get(..end).unwrap_or("").trim().to_owned();
            s = s.get(end..).unwrap_or("");
        }
        out.push((name, value));
        s = s.trim().trim_start_matches(',').trim();
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn params_and_paths() {
        let p = parse_auth_params(
            r#"username="ada", realm="akit", nonce="n", uri="rtsp://h/live/cam", response="r", qop=auth, nc=00000001, cnonce="c\"x""#,
        );
        let get = |k: &str| p.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("username"), Some("ada"));
        assert_eq!(get("qop"), Some("auth"));
        assert_eq!(get("cnonce"), Some("c\"x"));
        assert_eq!(stream_of("live/cam/trackID=1"), "live/cam");
        assert_eq!(stream_of("live/cam/streamid=0"), "live/cam");
        assert_eq!(stream_of("live/cam"), "live/cam");
        assert_eq!(stream_of("live/trackID=x"), "live/trackID=x");
        assert!(same_uri(
            "/live/cam?token=T",
            "rtsp://h:8554/live/cam?token=T"
        ));
        assert!(same_uri("rtsp://h/live/cam", "rtsp://other/live/cam"));
        assert!(!same_uri("/live/other", "rtsp://h/live/cam"));
        assert!(!same_uri("", "rtsp://h/live/cam"));
        assert_eq!(path_query("rtsp://h"), "/");
        assert_eq!(path_query("rtsp://h?x"), "/?x");
    }

    #[test]
    fn nonces() {
        let a = RtspAuth::new("akit", &["digest", "basic"]);
        let now = 1_700_000_000;
        let n = a.nonce(now);
        assert_eq!(a.nonce_valid(&n, now), (true, true));
        assert_eq!(a.nonce_valid(&n, now + NONCE_LIFETIME + 1), (true, false));
        let b = RtspAuth::new("akit", &["digest"]);
        assert_eq!(b.nonce_valid(&n, now), (false, false));
        assert_eq!(a.nonce_valid("short", now), (false, false));
        // RFC 2617's example (3.5): Mufasa, "Circle Of Life".
        assert_eq!(
            digest_response(
                "Mufasa",
                "testrealm@host.com",
                "Circle Of Life",
                "GET",
                "/dir/index.html",
                "dcd98b7102dd2f0e8b11d0f600bfb0c093",
                "auth",
                "00000001",
                "0a4f113b"
            ),
            "6629fae49393a05397450978507c4ef1"
        );
    }
}
