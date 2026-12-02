//! What the cache adds to akit's Admin API (I215, fit's `middleware/cache`'s `admin.go`): `GET
//! /cache` and `POST /cache/purge` (I69, fit's `admin/cache.go`), what each cache zone keeps, and
//! purges of what a zone (or every zone) keeps by URL, URL prefix, tag, or all of it; and
//! `GET /config/check`'s differences of the zones a route uses and none holds.
//!
//! Both run on the API's I/O thread. Neither blocks it: a purge takes the cache's locks for as
//! long as finding and dropping its keys takes, and the files it removes from a disk tier go on
//! that cache's disk pool.

use std::collections::BTreeSet;
use std::sync::Arc;

use akio_http::{Method, Response};
use akit_admin::check::{DRIFT, Difference, INFO, reapply};
use akit_admin::{LocalRequest, error, json, not_allowed};
use akit_config::value::Value;
use akit_module::{AdminSetup, Package, Running};

use crate::{PurgeError, Selection};

/// `GET /cache` and `POST /cache/purge`.
pub const CAP_CACHE: &str = "cache";
/// `POST /cache/purge` takes `prefixes`.
pub const CAP_CACHE_PREFIX: &str = "cache.prefix";

/// The cache's endpoints and drift check (its module, `cache`, is in [`crate::MODULES`]).
pub const PACKAGE: Package = Package {
    capabilities: &[CAP_CACHE, CAP_CACHE_PREFIX],
    admin: Some(admin),
    ..Package::new("akit-cache")
};

fn admin(s: &mut AdminSetup<'_>) -> Result<Option<Box<dyn Running>>, String> {
    add(s.opts);
    Ok(None)
}

/// Adds `/cache`, `/cache/purge` and the zones' drift check to the Admin API's `opts`.
pub fn add(opts: &mut akit_admin::Options) {
    opts.json_endpoints.push(("/cache", Arc::new(serve)));
    opts.drift.push(Arc::new(check_cache));
}

/// `/cache` and `/cache/purge`; `body` whether the body was read.
fn serve(r: &LocalRequest, body: bool) -> Option<Response> {
    let read = matches!(r.method, Method::Get | Method::Head);
    Some(match r.path.as_str() {
        "/cache" if read => zones(),
        "/cache" => not_allowed("GET, HEAD"),
        "/cache/purge" if r.method == Method::Post && !body => return None,
        "/cache/purge" if r.method == Method::Post => answer(&r.body),
        "/cache/purge" => not_allowed("POST"),
        _ => error(404, "there is no such endpoint"),
    })
}

/// `GET /cache`: what each cache zone keeps, `[{"zone", "keys", "bytes", "disk_entries",
/// "disk_bytes", "disk_path"}]`, by name.
fn zones() -> Response {
    let mut b = crate::zones_json();
    b.push('\n');
    json(200, b)
}

/// `POST /cache/purge`: `{"zone", "urls", "prefixes", "tags", "all"}`, JSON within
/// `max_config_bytes`; `{"purged": n}`, the keys removed; 404 for a zone no cache uses, 400 for a
/// body that names nothing to purge or a URL that is not one.
fn answer(data: &[u8]) -> Response {
    let (zone, sel) = match request(data) {
        Ok(r) => r,
        Err(msg) => return error(400, &format!("the body: {msg}")),
    };
    if sel.is_empty() {
        return error(400, "name urls, prefixes, tags, or all");
    }
    match crate::purge(&zone, &sel) {
        Ok(n) => json(200, format!("{{\"purged\":{n}}}\n")),
        Err(e @ PurgeError::NoZone(_)) => error(404, &e.to_string()),
        Err(e) => error(400, &e.to_string()),
    }
}

/// The zone and the selection a purge's body names. Members it does not know are ignored and
/// `null` is a member left out, as Go's `json.Unmarshal` reads fit's `purgeRequest`.
fn request(data: &[u8]) -> Result<(String, Selection), String> {
    let text = std::str::from_utf8(data).map_err(|_| "not UTF-8".to_owned())?;
    let v = akit_config::value::parse(text).map_err(|errs| {
        errs.as_slice()
            .first()
            .map_or_else(|| "not JSON".to_owned(), |e| e.msg.clone())
    })?;
    let Value::Object(members) = v else {
        return Err("not a JSON object".to_owned());
    };
    let mut zone = String::new();
    let mut sel = Selection::default();
    for (name, v) in members {
        match name.as_str() {
            "zone" => zone = string(&name, v)?.unwrap_or_default(),
            "urls" => sel.urls = strings(&name, v)?,
            "prefixes" => sel.prefixes = strings(&name, v)?,
            "tags" => sel.tags = strings(&name, v)?,
            "all" => match v {
                Value::Bool(b) => sel.all = b,
                Value::Null => {}
                _ => return Err("all is true or false".to_owned()),
            },
            _ => {}
        }
    }
    Ok((zone, sel))
}

fn string(name: &str, v: Value) -> Result<Option<String>, String> {
    match v {
        Value::String(s) => Ok(Some(s)),
        Value::Null => Ok(None),
        _ => Err(format!("{name} is a string")),
    }
}

fn strings(name: &str, v: Value) -> Result<Vec<String>, String> {
    match v {
        Value::Array(items) => items
            .into_iter()
            .map(|i| match i {
                Value::String(s) => Ok(s),
                _ => Err(format!("{name} is an array of strings")),
            })
            .collect(),
        Value::Null => Ok(Vec::new()),
        _ => Err(format!("{name} is an array of strings")),
    }
}

fn arr(v: Option<&Value>) -> &[Value] {
    match v {
        Some(Value::Array(a)) => a,
        _ => &[],
    }
}

fn str_of<'v>(v: &'v Value, k: &str) -> &'v str {
    match v.get(k) {
        Some(Value::String(s)) => s,
        _ => "",
    }
}

fn s(v: &str) -> Value {
    Value::String(v.to_owned())
}

/// The cache zones a route uses and none holds, which applying the config again opens, and those
/// kept though no route uses them now.
fn check_cache(effective: &Value, diffs: &mut Vec<Difference>) {
    let mut in_use = BTreeSet::new();
    for r in arr(effective.get("routes")) {
        for m in arr(r.get("middleware")) {
            if str_of(m, "module") == "cache" {
                let z = m.get("params").map_or("", |p| str_of(p, "zone"));
                in_use.insert(if z.is_empty() { "default" } else { z }.to_owned());
            }
        }
    }
    let zones = crate::zones();
    for name in &in_use {
        if zones.iter().any(|z| &z.zone == name) {
            continue;
        }
        let mut d = Difference::new(format!("cache:zone:{name}:missing"), "cache", DRIFT, name);
        d.detail = format!("a route uses cache zone {name}, but no zone of that name is running");
        d.config = Some(s(name));
        d.fixes = vec![reapply("apply the config again to open the zone")];
        diffs.push(d);
    }
    for z in &zones {
        if in_use.contains(&z.zone) {
            continue;
        }
        let mut d = Difference::new(
            format!("cache:zone:{}:kept", z.zone),
            "cache",
            INFO,
            &z.zone,
        );
        d.detail = format!(
            "cache zone {} is kept, though no route uses it now: a config applied before still \
             holds it",
            z.zone
        );
        let n = |v: u64| Value::Number(v.to_string());
        d.running = Some(Value::Object(vec![
            ("keys".to_owned(), n(z.keys as u64)),
            ("bytes".to_owned(), n(z.bytes)),
            ("disk_entries".to_owned(), n(z.disk_entries)),
            ("disk_bytes".to_owned(), n(z.disk_bytes)),
        ]));
        diffs.push(d);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn requests() {
        let (zone, sel) = request(
            br#"{"zone": "z", "urls": ["http://h/a"], "prefixes": null, "tags": ["t"], "all": false, "other": 1}"#,
        )
        .unwrap();
        assert_eq!(zone, "z");
        assert_eq!(sel.urls, ["http://h/a"]);
        assert!(sel.prefixes.is_empty() && !sel.all);
        assert_eq!(sel.tags, ["t"]);
        for bad in [
            &b"not json"[..],
            b"[]",
            br#"{"zone": 1}"#,
            br#"{"urls": "http://h/"}"#,
            br#"{"tags": [1]}"#,
            br#"{"all": "yes"}"#,
            b"\xff",
        ] {
            assert!(request(bad).is_err(), "{}", String::from_utf8_lossy(bad));
        }
    }
}
