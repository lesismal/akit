//! fit's `config/mediaauth_test.go` and `config/streaming_test.go`, ported (I120; a policy's
//! `url_signing`, I144; the role's `channels`, I145). What fit reads there and akit does not yet (the
//! role's `push`, RTSP's `auth_methods` and `realm`) is refused as not supported yet.

use super::*;
use crate::from_json;

fn refused(doc: &str, want: &str) {
    match from_json(doc, None) {
        Ok(_) => panic!("{doc:.200}: loaded, want {want:?}"),
        Err(e) => {
            let s = e.to_string();
            assert!(s.contains(want), "{doc:.200}: {s}, want {want:?}");
        }
    }
}

fn loads(doc: &str) -> crate::Config {
    match from_json(doc, None) {
        Ok(c) => c,
        Err(e) => panic!("{doc:.200}: refused: {e}"),
    }
}

/// fit's `TestMediaAuth`.
#[test]
fn media_auth() {
    let sum = "ab".repeat(32);
    let good = format!(
        r#"{{"listeners": [{{"name": "w", "address": ":8080"}}], "media_auth": [
		{{"name": "live", "secret": "0123456789abcdef", "public": ["play"], "token_ttl": "1h",
		 "tokens": [{{"name": "obs", "token": "0123456789abcdef-x", "publish": ["live/*"]}},
		            {{"token_sha256": "{sum}", "play": ["*"]}}],
		 "users": [{{"name": "alice", "password": "pw", "publish": ["alice-*"], "play": ["*"]}},
		           {{"name": "bob", "password_hash": "$2a$10$abcdefghijklmnopqrstuuJ5VrFz8Z1G0gq8x0bq4d8bGHT3fYz1m"}}]}},
		{{"name": "open", "public": ["publish", "play"]}}]}}"#
    );
    let c = loads(&good);
    let m = c.media_auth.iter().find(|p| p.name == "live").unwrap();
    assert_eq!(m.ttl(), Duration::from_secs(3600));
    assert_eq!(m.tokens[1].hash_bytes(), Some([0xab; 32]));
    assert_eq!(m.tokens[0].hash_bytes(), None);
    assert!(m.is_public(MediaAction::Play) && !m.is_public(MediaAction::Publish));
    let open = c.media_auth.iter().find(|p| p.name == "open").unwrap();
    assert_eq!(open.ttl(), DEFAULT_MEDIA_TOKEN_TTL);
    assert!(!c.media_auth.iter().any(|p| p.name == "nope"));
    assert!(valid_media_pattern("live/*"));
    for bad in ["", "a b", &"a".repeat(257)] {
        assert!(!valid_media_pattern(bad), "{bad:?}");
    }
    // A policy whose secret is a file lets someone in, and cannot also set secret; the file
    // itself is read when the policy is compiled, not here.
    let c = loads(
        r#"{"listeners": [{"name": "w", "address": ":8080"}], "media_auth": [{"name": "f", "secret_file": "/tmp/akit-media-secret"}]}"#,
    );
    assert_eq!(c.media_auth[0].secret_file, "/tmp/akit-media-secret");
    let doc = |policy: &str| {
        format!(
            r#"{{"listeners": [{{"name": "w", "address": ":8080"}}], "media_auth": [{policy}]}}"#
        )
    };
    for (bad, want) in [
        (r#"{"name": "a"}"#, "lets no one in"),
        (r#"{"name": "-a", "public": ["play"]}"#, "not a valid name"),
        (
            r#"{"name": "a", "public": ["play"]}, {"name": "a", "public": ["play"]}"#,
            "already named",
        ),
        (r#"{"name": "a", "public": ["watch"]}"#, "watch"),
        (
            r#"{"name": "a", "public": ["play", "play"]}"#,
            "listed twice",
        ),
        (r#"{"name": "a", "secret": "short"}"#, "at least 16"),
        (
            r#"{"name": "a", "secret": "0123456789abcdef", "secret_file": "/tmp/akit-secret"}"#,
            "set secret or secret_file",
        ),
        (
            r#"{"name": "a", "tokens": [{"play": ["*"]}]}"#,
            "set token or token_sha256",
        ),
        (
            r#"{"name": "a", "tokens": [{"token": "0123456789abcdef", "token_sha256": "00"}]}"#,
            "set token or token_sha256",
        ),
        (
            r#"{"name": "a", "tokens": [{"token": "short"}]}"#,
            "at least 16",
        ),
        (
            r#"{"name": "a", "tokens": [{"token_sha256": "abc"}]}"#,
            "64 hex digits",
        ),
        (
            r#"{"name": "a", "tokens": [{"name": "x", "token": "0123456789abcdef"}, {"name": "x", "token": "0123456789abcdeg"}]}"#,
            "another token is already named",
        ),
        (
            r#"{"name": "a", "tokens": [{"token": "0123456789abcdef", "publish": ["a b"]}]}"#,
            "not a stream pattern",
        ),
        (
            r#"{"name": "a", "tokens": [{"token": "0123456789abcdef", "play": [""]}]}"#,
            "not a stream pattern",
        ),
        (
            r#"{"name": "a", "users": [{"name": "a:b", "password": "p"}]}"#,
            "not a user name",
        ),
        (
            r#"{"name": "a", "users": [{"name": "u", "password": "p"}, {"name": "u", "password": "q"}]}"#,
            "already named",
        ),
        (
            r#"{"name": "a", "users": [{"name": "u"}]}"#,
            "set password or password_hash",
        ),
        (
            r#"{"name": "a", "users": [{"name": "u", "password_hash": "plain"}]}"#,
            "not a bcrypt hash",
        ),
        // url_signing (I144).
        (
            r#"{"name": "a", "public": ["publish"], "url_signing": {}}"#,
            "url_signing needs a key",
        ),
        (
            r#"{"name": "a", "secret": "0123456789abcdef", "url_signing": {"bind_address": "host"}}"#,
            r#""host" is not one of"#,
        ),
        (
            r#"{"name": "a", "secret": "0123456789abcdef", "url_signing": {"on_limit": "wait"}}"#,
            r#""wait" is not one of"#,
        ),
        (
            r#"{"name": "a", "secret": "0123456789abcdef", "url_signing": {"max_sessions": -1}}"#,
            "max_sessions",
        ),
        (
            r#"{"name": "a", "secret": "0123456789abcdef", "url_signing": {"max_tracked_sessions": -1}}"#,
            "max_tracked_sessions",
        ),
        (
            r#"{"name": "a", "secret": "0123456789abcdef", "url_signing": {"play_grace": "-1s"}}"#,
            "play_grace",
        ),
        (
            r#"{"name": "a", "secret": "0123456789abcdef", "url_signing": {"referers": ["example.com"]}}"#,
            "not an origin",
        ),
        (
            r#"{"name": "a", "secret": "0123456789abcdef", "url_signing": {"origins": ["https://a b"]}}"#,
            "not an origin",
        ),
        (
            r#"{"name": "a", "secret": "0123456789abcdef", "url_signing": {"trusted_proxies": ["x"]}}"#,
            "not an IP address",
        ),
        (
            r#"{"name": "a", "secret": "0123456789abcdef", "url_signing": {"wait": 1}}"#,
            "wait",
        ),
    ] {
        refused(&doc(bad), want);
    }
    let many = format!(
        r#"{{"name": "a", "secret": "0123456789abcdef", "url_signing": {{"referers": [{}"https://a"]}}}}"#,
        r#""https://a","#.repeat(256)
    );
    refused(&doc(&many), "at most 256");
}

/// fit's `TestURLSigning`: `url_signing` and its defaults.
#[test]
fn url_signing() {
    let c = loads(
        r#"{"listeners": [{"name": "w", "address": ":8080"}], "media_auth": [
		{"name": "a", "secret": "0123456789abcdef", "url_signing": {"ttl": "1m", "play_grace": "5m", "session_idle": "30s",
		 "max_tracked_sessions": 10, "max_sessions": 2, "on_limit": "end_oldest", "bind_address": "subnet", "cookie": true,
		 "referers": ["https://*.Example.com"], "origins": ["http://localhost:8080"], "trusted_proxies": ["10.0.0.0/8", "::1"]}},
		{"name": "b", "secret": "0123456789abcdef", "url_signing": {}}]}"#,
    );
    let u = c.media_auth[0].url_signing.as_ref().unwrap();
    assert_eq!(u.url_ttl(), Duration::from_secs(60));
    assert_eq!(u.grace(), Duration::from_secs(300));
    assert_eq!(u.idle(), Duration::from_secs(30));
    assert_eq!(u.tracked(), 10);
    assert!(u.cookie && u.subnet && u.end_oldest && u.max_sessions == 2);
    assert_eq!(u.referers, ["https://*.example.com"]);
    assert_eq!(u.trusted_proxies, ["10.0.0.0/8", "::1"]);
    let d = c.media_auth[1].url_signing.as_ref().unwrap();
    assert_eq!(
        (d.url_ttl(), d.grace(), d.idle(), d.tracked()),
        (
            DEFAULT_URL_TTL,
            DEFAULT_PLAY_GRACE,
            DEFAULT_SESSION_IDLE,
            DEFAULT_TRACKED_SESSIONS
        )
    );
    assert!(valid_origin_pattern("https://[::1]:8080"));
    assert!(!valid_origin_pattern("ftp://a") && !valid_origin_pattern("https://"));
    assert_eq!(
        addr_or_prefix("10.0.0.0/8"),
        Some(("10.0.0.0".parse().unwrap(), 8))
    );
    assert_eq!(addr_or_prefix("10.0.0.0/33"), None);
}

/// fit's `TestStreaming`.
#[test]
fn streaming() {
    let good = r#"{"media_auth": [{"name": "live", "public": ["play"]}], "streaming": {
		"max_streams": 8, "rtmp": {"listen": ":1935", "auth": "live", "idle_timeout": "5s"},
		"rtsp": {"listen": ":8554", "auth": "live"},
		"srt": {"listen": ":8890", "passphrase": "0123456789", "latency": "200ms"},
		"webrtc": {"listen": ":8188", "ice_servers": [{"urls": ["stun:stun.example.com"]}]}}}"#;
    let c = loads(good);
    let s = c.streaming.as_ref().unwrap();
    let (rtmp, rtsp, srt, w) = (
        s.rtmp.as_ref().unwrap(),
        s.rtsp.as_ref().unwrap(),
        s.srt.as_ref().unwrap(),
        s.webrtc.as_ref().unwrap(),
    );
    assert_eq!(s.streams(), 8);
    assert_eq!(s.players(), DEFAULT_STREAM_MAX_PLAYERS);
    assert_eq!(s.gop_cache(), DEFAULT_STREAM_GOP_CACHE_BYTES);
    assert_eq!(rtmp.idle(), Duration::from_secs(5));
    assert_eq!(rtmp.handshake(), DEFAULT_RTMP_HANDSHAKE_TIMEOUT);
    assert_eq!(rtmp.max_message(), DEFAULT_RTMP_MAX_MESSAGE_BYTES);
    assert_eq!(rtmp.conns(), DEFAULT_STREAM_MAX_CONNS);
    assert_eq!(rtmp.auth, "live");
    assert_eq!(rtsp.session(), DEFAULT_RTSP_SESSION_TIMEOUT);
    assert_eq!(rtsp.idle(), DEFAULT_RTSP_IDLE_TIMEOUT);
    assert_eq!(rtsp.realm_name(), "fit");
    assert_eq!(rtsp.methods(), vec!["digest"]);
    assert_eq!(rtsp.conns(), DEFAULT_STREAM_MAX_CONNS);
    assert_eq!(srt.latency_or(), Duration::from_millis(200));
    assert_eq!(srt.peer_idle(), DEFAULT_SRT_PEER_IDLE_TIMEOUT);
    assert_eq!(srt.conns(), DEFAULT_STREAM_MAX_CONNS);
    assert_eq!(w.sessions(), DEFAULT_STREAM_WEBRTC_MAX_SESSIONS);
    assert_eq!(w.connect(), DEFAULT_STREAM_WEBRTC_CONNECT_TIMEOUT);
    assert_eq!(w.offer_bytes(), DEFAULT_STREAM_WEBRTC_MAX_OFFER_BYTES);
    assert_eq!(w.ice_servers[0].urls, ["stun:stun.example.com"]);
    let doc = |streaming: &str| {
        format!(
            r#"{{"media_auth": [{{"name": "live", "public": ["play"]}}], "streaming": {streaming}}}"#
        )
    };
    for (bad, want) in [
        ("{}", "nothing takes streams in"),
        (
            r#"{"rtmp": {"listen": ":1935", "auth": "nope"}}"#,
            r#"no media_auth policy named "nope""#,
        ),
        (
            r#"{"rtsp": {"listen": ":8554", "auth": "nope"}}"#,
            r#"no media_auth policy named "nope""#,
        ),
        (
            r#"{"srt": {"listen": ":8890", "auth": "nope"}}"#,
            r#"no media_auth policy named "nope""#,
        ),
        (r#"{"rtmp": {"listen": "1935"}}"#, "not a host and port"),
        (
            r#"{"rtmp": {"listen": ":1935"}, "rtsp": {"listen": ":1935"}}"#,
            "streaming.rtmp listens on TCP :1935 already",
        ),
        (
            r#"{"srt": {"listen": ":9000"}, "webrtc": {"listen": ":9000"}}"#,
            "streaming.srt listens on UDP :9000 already",
        ),
        (
            r#"{"srt": {"listen": ":8890", "passphrase": "short"}}"#,
            "10 to 79",
        ),
        (
            r#"{"webrtc": {"listen": ":8188", "public_ips": ["nope"]}}"#,
            "nope",
        ),
        (
            r#"{"webrtc": {"listen": ":8188", "public_ips": ["0.0.0.0"]}}"#,
            "wildcard",
        ),
        (
            r#"{"webrtc": {"listen": ":8188", "ice_servers": [{"urls": ["http://x"]}]}}"#,
            "not a stun:",
        ),
        (
            r#"{"webrtc": {"listen": ":8188", "ice_servers": [{"urls": ["stun:x"], "username": "a\"b"}]}}"#,
            "double quote",
        ),
        (
            r#"{"webrtc": {"listen": ":8188", "max_offer_bytes": 100000}}"#,
            "65536",
        ),
        (r#"{"rtmp": {}}"#, "listen"),
        (
            r#"{"rtsp": {"listen": ":8554", "auth_methods": ["ntlm"]}}"#,
            "is not digest or basic",
        ),
        (
            r#"{"rtsp": {"listen": ":8554", "auth_methods": ["basic", "basic"]}}"#,
            "listed twice",
        ),
        (
            r#"{"rtsp": {"listen": ":8554", "realm": "a\"b"}}"#,
            "double quote",
        ),
        // Not run by akit yet: Multipath TCP, and the media library's channels and push targets.
        (
            r#"{"rtmp": {"listen": ":1935", "mptcp": true}}"#,
            "not supported yet",
        ),
        (r#"{"channels": []}"#, "nothing takes streams in"),
    ] {
        refused(&doc(bad), want);
    }
}

/// The `media_auth` list and `streaming` come from one file each, and the policies a role names
/// may be in another.
#[test]
fn across_files() {
    use crate::{Format, Source, from_sources};
    let files = |a: &'static str, b: &'static str| {
        from_sources(&[
            Source {
                name: Some("a.json"),
                format: Format::Json,
                src: a,
            },
            Source {
                name: Some("b.json"),
                format: Format::Json,
                src: b,
            },
        ])
    };
    let a = r#"{"media_auth": [{"name": "live", "public": ["play"]}]}"#;
    let b = r#"{"streaming": {"rtmp": {"listen": ":1935", "auth": "live"}}}"#;
    let c = files(a, b).unwrap();
    assert_eq!(c.media_auth.len(), 1);
    let e = files(a, a).unwrap_err();
    assert!(e.to_string().contains("also given in a.json"), "{e}");
}

#[test]
fn ice_urls() {
    for good in [
        "stun:stun.example.com",
        "TURN:t.example.com:3478?transport=tcp",
    ] {
        assert!(ice_url(good), "{good}");
    }
    for bad in ["stun:", "stun://x", "http://x", "stun:a b", "x"] {
        assert!(!ice_url(bad), "{bad}");
    }
    assert!(valid_user_name("alice") && !valid_user_name("") && !valid_user_name("a\tb"));
}

/// The `httpflv` and `hls` handlers' params (I123): fit's checks of `prefix`, `part_duration` and
/// `format`, and the policy their `auth` names, handed to them.
#[test]
fn handlers() {
    let doc = |module: &str, params: &str| {
        format!(
            r#"{{"listeners": [{{"name": "w", "address": ":8080"}}], "media_auth": [{{"name": "live", "public": ["play"]}}],
              "routes": [{{"handler": {{"module": "{module}", "params": {params}}}}}]}}"#
        )
    };
    let c = loads(&doc(
        "hls",
        r#"{"prefix": "/hls", "auth": "live", "format": "ts"}"#,
    ));
    let crate::Handler::Hls(h) = &c.routes[0].handler else {
        panic!("{:?}", c.routes[0].handler)
    };
    assert_eq!(h.prefix, "/hls/");
    assert_eq!(h.format, HlsFormat::Ts);
    assert_eq!(h.policy.as_ref().map(|p| p.name.as_str()), Some("live"));
    assert_eq!(h.target(), DEFAULT_HLS_TARGET_DURATION);
    assert_eq!(h.playlist(), DEFAULT_HLS_PLAYLIST_SIZE);
    assert_eq!(h.bytes(), DEFAULT_HLS_MAX_BYTES);
    assert_eq!(h.idle(), DEFAULT_HLS_IDLE_TIMEOUT);
    let c = loads(&doc("httpflv", "{}"));
    let crate::Handler::HttpFlv(f) = &c.routes[0].handler else {
        panic!()
    };
    assert_eq!((f.prefix.as_str(), f.policy.is_none()), ("/", true));
    for (module, params, want) in [
        (
            "httpflv",
            r#"{"auth": "nope"}"#,
            r#"no media_auth policy named "nope""#,
        ),
        (
            "hls",
            r#"{"auth": "nope"}"#,
            r#"no media_auth policy named "nope""#,
        ),
        ("httpflv", r#"{"prefix": "flv/"}"#, "does not start with /"),
        (
            "hls",
            r#"{"part_duration": "50ms"}"#,
            "between 100ms and 5s",
        ),
        ("hls", r#"{"format": "mp4"}"#, "mp4"),
        ("hls", r#"{"playlist_size": 101}"#, "100"),
        ("hls", r#"{"segments": 3}"#, "unknown field"),
    ] {
        refused(&doc(module, params), want);
    }
}

/// The `stream_whip` and `stream_whep` handlers' params (I124): their default prefixes, fit's
/// checks of `stream` and `prefix`, and the policy `auth` names.
#[test]
fn rtc_handlers() {
    let doc = |module: &str, params: &str| {
        format!(
            r#"{{"listeners": [{{"name": "w", "address": ":8080"}}], "media_auth": [{{"name": "live", "public": ["play"]}}],
              "routes": [{{"handler": {{"module": "{module}", "params": {params}}}}}]}}"#
        )
    };
    let c = loads(&doc("stream_whip", "{}"));
    let crate::Handler::StreamWhip(h) = &c.routes[0].handler else {
        panic!("{:?}", c.routes[0].handler)
    };
    assert_eq!((h.prefix.as_str(), h.stream.as_str()), ("/whip/", ""));
    let c = loads(&doc(
        "stream_whep",
        r#"{"prefix": "/play", "stream": "live/cam", "auth": "live"}"#,
    ));
    let crate::Handler::StreamWhep(h) = &c.routes[0].handler else {
        panic!("{:?}", c.routes[0].handler)
    };
    assert_eq!(
        (h.prefix.as_str(), h.stream.as_str()),
        ("/play/", "live/cam")
    );
    assert_eq!(h.policy.as_ref().map(|p| p.name.as_str()), Some("live"));
    let c = loads(&doc("stream_whep", r#"{"prefix": ""}"#));
    let crate::Handler::StreamWhep(h) = &c.routes[0].handler else {
        panic!()
    };
    assert_eq!(h.prefix, "/whep/");
    for (module, params, want) in [
        (
            "stream_whip",
            r#"{"stream": "live/../cam"}"#,
            r#""live/../cam" is not a stream's path"#,
        ),
        (
            "stream_whep",
            r#"{"prefix": "/whep/", "auth": "no"}"#,
            r#"no media_auth policy named "no""#,
        ),
        (
            "stream_whip",
            r#"{"prefix": "whip"}"#,
            "does not start with /",
        ),
        ("stream_whep", r#"{"max_sessions": 3}"#, "unknown field"),
    ] {
        refused(&doc(module, params), want);
    }
    assert!(valid_stream("live/cam-1.x_y~z") && !valid_stream("live//cam"));
    assert!(!valid_stream("") && !valid_stream("a/./b") && !valid_stream(&"a".repeat(257)));
}
