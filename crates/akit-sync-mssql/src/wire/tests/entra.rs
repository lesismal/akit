//! Entra ID's tokens against fake token endpoints: fit's `entra_test.go`.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};

use akio_crypto::base64::URL_SAFE_NO_PAD;
use akio_crypto::hash::Sha1;
use akio_crypto::rsa::HashAlg;
use akit_sync::{Ctx, Value, parse_plain};

use super::super::entra::{
    ClientCertificate, DEFAULT_ENTRA_RESOURCE, DEFAULT_IMDS_ENDPOINT, EntraClient, Env, escape,
    seconds,
};
use super::fake::net;
use crate::http_fake::{HttpFake, respond, rsa_cert, rsa_public};

fn env_of(vars: &[(&str, &str)]) -> Env {
    let m: HashMap<String, String> = vars
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    Arc::new(move |k| m.get(k).cloned())
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn client() -> EntraClient {
    EntraClient::new(&net()).with_env(env_of(&[]))
}

/// A field of a JSON object's text, as a string (numbers too).
fn field(json: &[u8], name: &str) -> String {
    let Ok(Value::Map(fs)) = parse_plain(std::str::from_utf8(json).unwrap()) else {
        panic!("not an object");
    };
    match fs.into_iter().find(|f| f.name == name).map(|f| f.value) {
        Some(Value::String(s)) => s,
        Some(Value::Int(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// A client secret: the client credentials flow's form at the tenant's endpoint, the token kept
/// until five minutes before it expires.
#[test]
fn entra_secret() {
    let calls = Arc::new(AtomicU32::new(0));
    let c2 = Arc::clone(&calls);
    let srv = HttpFake::start(move |r| {
        let n = c2.fetch_add(1, Ordering::SeqCst) + 1;
        if r.method != "POST"
            || r.path != "/tenant-1/oauth2/v2.0/token"
            || r.form("grant_type") != "client_credentials"
            || r.form("client_id") != "app-1"
            || r.form("client_secret") != "s3cret"
            || r.form("scope") != "https://database.windows.net/.default"
            || r.header("content-type") != "application/x-www-form-urlencoded"
        {
            return respond(
                400,
                "Bad Request",
                r#"{"error":"invalid_request","error_description":"bad form"}"#,
            );
        }
        respond(
            200,
            "OK",
            &format!(r#"{{"token_type":"Bearer","expires_in":3599,"access_token":"tok-{n}"}}"#),
        )
    });
    let now = Arc::new(AtomicI64::new(1_800_000_000));
    let n2 = Arc::clone(&now);
    let mut e = client().with_clock(Arc::new(move || n2.load(Ordering::SeqCst)));
    e.tenant_id = "tenant-1".into();
    e.client_id = "app-1".into();
    e.client_secret = "s3cret".into();
    e.authority = format!("{}/", srv.url);
    for _ in 0..2 {
        assert_eq!(e.token(&Ctx::new()).unwrap(), "tok-1");
    }
    assert_eq!(e.expires(), 1_800_000_000 + 3599);
    // 55 minutes on: less than five minutes left, a new one.
    now.fetch_add(55 * 60, Ordering::SeqCst);
    assert_eq!(e.token(&Ctx::new()).unwrap(), "tok-2");
    e.client_secret = "wrong".into();
    e.forget();
    let err = e.token(&Ctx::new()).unwrap_err();
    assert!(
        err.contains("400 Bad Request: invalid_request: bad form"),
        "{err}"
    );
    // A context that has ended asks nothing.
    let ctx = Ctx::new();
    ctx.cancel();
    e.forget();
    let before = calls.load(Ordering::SeqCst);
    assert!(e.token(&ctx).is_err());
    assert_eq!(calls.load(Ordering::SeqCst), before);
}

/// A certificate's client assertion: RS256, `x5t` the certificate's SHA-1, the token endpoint
/// its audience.
#[test]
fn entra_certificate() {
    let (der, pem) = rsa_cert();
    let endpoint = Arc::new(std::sync::Mutex::new(String::new()));
    let ep2 = Arc::clone(&endpoint);
    let srv = HttpFake::start(move |r| {
        if r.form("client_assertion_type")
            != "urn:ietf:params:oauth:client-assertion-type:jwt-bearer"
            || !r.form("client_secret").is_empty()
        {
            return respond(400, "Bad Request", "no assertion");
        }
        let a = r.form("client_assertion");
        let parts: Vec<&str> = a.split('.').collect();
        let head = URL_SAFE_NO_PAD.decode(parts[0]).unwrap();
        let claims = URL_SAFE_NO_PAD.decode(parts[1]).unwrap();
        let sig = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
        let thumb = URL_SAFE_NO_PAD.encode(Sha1::digest(&der));
        let signed = format!("{}.{}", parts[0], parts[1]);
        let aud = ep2.lock().unwrap().clone();
        let iat: i64 = field(&claims, "iat").parse().unwrap();
        let exp: i64 = field(&claims, "exp").parse().unwrap();
        if field(&head, "alg") != "RS256"
            || field(&head, "typ") != "JWT"
            || field(&head, "x5t") != thumb
            || field(&claims, "aud") != aud
            || field(&claims, "iss") != "app-1"
            || field(&claims, "sub") != "app-1"
            || field(&claims, "jti").len() != 32
            || field(&claims, "nbf") != iat.to_string()
            || exp != iat + 600
            || rsa_public()
                .verify_pkcs1v15(HashAlg::Sha256, signed.as_bytes(), &sig)
                .is_err()
        {
            return respond(401, "Unauthorized", "a bad assertion");
        }
        respond(
            200,
            "OK",
            r#"{"access_token":"cert-token","expires_in":"3600"}"#,
        )
    });
    *endpoint.lock().unwrap() = format!("{}/t/oauth2/v2.0/token", srv.url);
    let cert = ClientCertificate::from_pem(pem.as_bytes()).unwrap();
    let mut e = client();
    e.tenant_id = "t".into();
    e.client_id = "app-1".into();
    e.certificate = Some(cert);
    e.authority.clone_from(&srv.url);
    let at = unix_now();
    assert_eq!(e.token(&Ctx::new()).unwrap(), "cert-token");
    assert!(e.expires() >= at + 3599, "{}", e.expires());
    // Files that cannot sign: no certificate, no key, a key that is not RSA.
    let (ec, ec_key) = akio_x509::generate_simple_self_signed(["127.0.0.1"]).unwrap();
    for (bad, want) in [
        (String::new(), "no PEM certificate"),
        (ec.to_pem(), "no PEM private key"),
        (
            format!("{}{}", ec.to_pem(), ec_key.to_pkcs8_pem()),
            "not RSA",
        ),
    ] {
        let err = ClientCertificate::from_pem(bad.as_bytes()).unwrap_err();
        assert!(err.contains(want), "{err}");
    }
}

/// A managed identity: IMDS (`Metadata: true`, api-version 2018-02-01) and App Service's
/// endpoint (`X-IDENTITY-HEADER`, 2019-08-01) asked for the resource's token, with the client ID
/// of a user-assigned identity.
#[test]
fn entra_managed_identity() {
    let calls = Arc::new(AtomicU32::new(0));
    let c2 = Arc::clone(&calls);
    let srv = HttpFake::start(move |r| {
        c2.fetch_add(1, Ordering::SeqCst);
        if r.q("resource") != DEFAULT_ENTRA_RESOURCE {
            return respond(400, "Bad Request", "resource");
        }
        if r.path == "/imds" && r.header("Metadata") == "true" && r.q("api-version") == "2018-02-01"
        {
            let at = unix_now() + 3600;
            return respond(
                200,
                "OK",
                &format!(
                    r#"{{"access_token":"imds-{}","expires_on":"{at}"}}"#,
                    r.q("client_id")
                ),
            );
        }
        if r.path == "/appservice"
            && r.header("X-IDENTITY-HEADER") == "h1"
            && r.q("api-version") == "2019-08-01"
        {
            return respond(200, "OK", r#"{"access_token":"appservice","expires_on":1}"#);
        }
        respond(404, "Not Found", "not here")
    });
    let mut e = client();
    e.managed_identity = true;
    e.client_id = "mi-1".into();
    e.identity_endpoint = format!("{}/imds", srv.url);
    e.resource = DEFAULT_ENTRA_RESOURCE.into();
    assert_eq!(e.token(&Ctx::new()).unwrap(), "imds-mi-1");
    // Kept.
    assert_eq!(e.token(&Ctx::new()).unwrap(), "imds-mi-1");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let app = format!("{}/appservice", srv.url);
    let mut e = EntraClient::new(&net()).with_env(env_of(&[
        ("IDENTITY_ENDPOINT", &app),
        ("IDENTITY_HEADER", "h1"),
    ]));
    e.managed_identity = true;
    assert_eq!(e.token(&Ctx::new()).unwrap(), "appservice");
    // Expired on arrival: asked again.
    assert_eq!(e.token(&Ctx::new()).unwrap(), "appservice");
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    let nowhere = format!("{}/nowhere", srv.url);
    let mut e = EntraClient::new(&net()).with_env(env_of(&[
        ("IDENTITY_ENDPOINT", &nowhere),
        ("IDENTITY_HEADER", "h1"),
    ]));
    e.managed_identity = true;
    let err = e.token(&Ctx::new()).unwrap_err();
    assert!(err.contains("404 Not Found: not here"), "{err}");
    let mut e = client();
    e.managed_identity = true;
    e.identity_endpoint = "http://[::1".into();
    assert!(e.token(&Ctx::new()).is_err());
    // IDENTITY_ENDPOINT without IDENTITY_HEADER: IMDS's.
    for env in [env_of(&[]), env_of(&[("IDENTITY_ENDPOINT", &app)])] {
        let mut e = EntraClient::new(&net()).with_env(env);
        e.managed_identity = true;
        let r = e.identity_request().unwrap();
        assert!(
            r.url.starts_with(&format!("{DEFAULT_IMDS_ENDPOINT}?")),
            "{}",
            r.url
        );
        assert_eq!(r.headers, vec![("Metadata", "true".to_owned())]);
    }
}

/// Missing settings, an unreachable endpoint, a token without its field, an answer cut short.
#[test]
fn entra_refusals() {
    for (t, c, s) in [("", "a", "s"), ("t", "", "s"), ("t", "a", "")] {
        let mut e = client();
        (e.tenant_id, e.client_id, e.client_secret) = (t.into(), c.into(), s.into());
        assert!(e.token(&Ctx::new()).is_err());
    }
    for authority in ["http://127.0.0.1:1", "http://bad host"] {
        let mut e = client();
        (e.tenant_id, e.client_id, e.client_secret) = ("t".into(), "a".into(), "s".into());
        e.authority = authority.into();
        assert!(e.token(&Ctx::new()).is_err(), "{authority}");
    }
    let srv = HttpFake::start(|_| respond(200, "OK", r#"{"token_type":"Bearer"}"#));
    let mut e = client();
    (e.tenant_id, e.client_id, e.client_secret) = ("t".into(), "a".into(), "s".into());
    e.authority.clone_from(&srv.url);
    let err = e.token(&Ctx::new()).unwrap_err();
    assert!(err.contains("200 OK"), "{err}");
    // A body cut short.
    let cut = HttpFake::start(|_| {
        b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\n{".to_vec()
    });
    e.authority.clone_from(&cut.url);
    assert!(e.token(&Ctx::new()).is_err());
    assert_eq!(seconds(&Value::Bool(true)), None);
    assert_eq!(seconds(&Value::String("12".into())), Some(12));
    assert_eq!(seconds(&Value::Float(3.9)), Some(3));
    assert!(escape("t/x", false).contains("%2F"));
    assert_eq!(escape("a b", true), "a+b");
}
