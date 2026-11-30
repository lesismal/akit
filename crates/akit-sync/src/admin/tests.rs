//! The endpoints' parts that need no running server: routes, bodies and a dry run's options
//! (fit's `admin/sync_test.go` runs them through the Admin API; akit's `tests/sync_admin.rs`
//! does, with `akit sync`).

use super::*;

#[test]
fn routes() {
    let r = |p: &str| route_of(p).map(|(pat, _, name)| (pat, name));
    assert_eq!(
        r("/sync/pipelines"),
        Some(("/sync/pipelines", String::new()))
    );
    assert_eq!(
        r("/sync/pipelines/a%20b"),
        Some(("/sync/pipelines/{name}", "a b".into()))
    );
    assert_eq!(
        r("/sync/pipelines/p/checkpoint"),
        Some(("/sync/pipelines/{name}/checkpoint", "p".into()))
    );
    assert_eq!(
        r("/sync/pipelines/p/dry-run"),
        Some(("/sync/pipelines/{name}/dry-run", "p".into()))
    );
    assert_eq!(r("/sync/test"), Some(("/sync/test", String::new())));
    assert_eq!(
        r("/sync/pipelines/p/dead-letters"),
        Some(("/sync/pipelines/{name}/dead-letters", "p".into()))
    );
    assert_eq!(
        r("/sync/pipelines/p/dead-letters/replay"),
        Some(("/sync/pipelines/{name}/dead-letters/replay", "p".into()))
    );
    for bad in [
        "/sync",
        "/sync/",
        "/sync/pipelines/",
        "/sync/pipelines/p/x",
        "/sync/nope",
    ] {
        assert!(r(bad).is_none(), "{bad}");
    }
    let r = not_allowed(&["GET", "POST"]);
    assert_eq!(r.status, 405);
    assert_eq!(r.headers.get("Allow"), Some("GET, HEAD, POST"));
}

#[test]
fn bodies() {
    let json = Some("application/json; charset=utf-8");
    let b = Body::read(br#"{"Action": "pause", "confirm": true, "limit": 3}"#, json).unwrap();
    assert_eq!(b.string("action").unwrap(), "pause");
    assert!(b.bool("confirm").unwrap());
    assert_eq!(b.int("limit").unwrap(), 3);
    assert!(b.string("limit").is_err() && b.bool("action").is_err() && b.int("action").is_err());
    let b = Body::read(br#"{"position": {"n": 1}, "position": {"n" : 2}}"#, json).unwrap();
    assert_eq!(b.raw("position"), Some(r#"{"n" : 2}"#));
    assert!(Body::read(b"", None).unwrap().raw("x").is_none());
    assert!(Body::read(b"null", json).unwrap().members.is_empty());
    assert_eq!(Body::read(b"{}", Some("text/plain")).err().unwrap().0, 415);
    for bad in [&b"[]"[..], b"{", b"\xff"] {
        assert_eq!(Body::read(bad, json).err().unwrap().0, 400);
    }
    let b = Body::read(br#"{"ids": [3, 1], "all": false}"#, json).unwrap();
    assert_eq!(b.ids("ids").unwrap(), [3, 1]);
    assert!(b.ids("none").unwrap().is_empty());
    for bad in [
        &br#"{"ids": 3}"#[..],
        br#"{"ids": ["1"]}"#,
        br#"{"ids": [-1]}"#,
    ] {
        assert_eq!(
            Body::read(bad, json).unwrap().ids("ids").err().unwrap().0,
            400
        );
    }
    assert_eq!(
        query_all(Some("id=1&all=1&id=2%32&x"), "id"),
        ["1".to_owned(), "22".to_owned()]
    );
    assert!(query_all(None, "id").is_empty());
    assert!(parse_bool(Some("1")) && parse_bool(Some("true")) && !parse_bool(Some("yes")));
    assert!(!parse_bool(None));
}

#[test]
fn dry_run_bodies() {
    let json = Some("application/json");
    let o =
        |s: &str, config: bool| dry_run_options(&Body::read(s.as_bytes(), json).unwrap(), config);
    assert_eq!(o("{}", false).unwrap(), DryRunOptions::default());
    let d = o(r#"{"limit": 5, "timeout": "1.5s", "from": "start"}"#, false).unwrap();
    assert_eq!(
        (d.limit, d.timeout, d.from_start),
        (5, Duration::from_millis(1500), true)
    );
    assert!(o("{}", true).unwrap().from_start);
    for (bad, config) in [
        (r#"{"limit": -1}"#, false),
        (r#"{"limit": 1001}"#, false),
        (r#"{"timeout": "2m"}"#, false),
        (r#"{"timeout": "0s"}"#, false),
        (r#"{"timeout": "x"}"#, false),
        (r#"{"from": "middle"}"#, false),
        (r#"{"from": "checkpoint"}"#, true),
    ] {
        assert_eq!(o(bad, config).err().map(|r| r.0), Some(400), "{bad}");
    }
}
