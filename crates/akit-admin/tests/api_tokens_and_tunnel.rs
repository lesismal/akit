//! Integration tests for I224 (fit I251 + I254):
//! - Named Admin API tokens kept in the encrypted store (`/api-tokens`), checked beside
//!   `admin.token_file`, enforcing auth once any token exists.
//! - The Admin API's encrypted TLS tunnel (`admin.tunnel`, `GET /admin-api`, `PUT /admin-api/tunnel`,
//!   `DELETE /admin-api/tunnel`, `GET /status` `admin` field, self-signed cert + fingerprint).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use akio::tls::{ClientConfig, Tls};
use akio::{Conn, Engine, Handler};
use akit_admin::apitokens::SECTION_API_TOKENS;
use akit_admin::store::Store;
use akit_admin::tunnel::{SECTION_ADMIN_TUNNEL, SECTION_ADMIN_TUNNEL_CERT};
use akit_admin::{Configs, Options, SOURCE_FILE, Server};
use akit_config::value::Value;

fn tmp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "akit-admin-i224-{name}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Sends one HTTP/1.1 request over plain TCP and returns `(status, response_body)`.
fn http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: &str,
) -> (u16, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    if !body.is_empty() {
        req.push_str("Content-Type: application/json\r\n");
    }
    if let Some(t) = token {
        req.push_str(&format!("Authorization: Bearer {t}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    s.write_all(req.as_bytes()).unwrap();
    let mut raw = String::new();
    let _ = s.read_to_string(&mut raw);
    let (head, resp_body) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse::<u16>().ok())
        .unwrap_or(0);
    (status, resp_body.to_owned())
}

/// Sends one HTTP/1.1 request over TLS (pinned to `fp_hex`) via akio's TLS client.
fn https_pinned(
    addr: SocketAddr,
    fp_hex: &str,
    method: &str,
    path: &str,
    token: Option<&str>,
) -> (u16, String) {
    let mut pin = [0u8; 32];
    for (i, chunk) in fp_hex.as_bytes().chunks(2).enumerate() {
        pin[i] = u8::from_str_radix(std::str::from_utf8(chunk).unwrap(), 16).unwrap();
    }
    let tls_cfg = ClientConfig::builder()
        .pin_sha256(vec![pin])
        .alpn([b"http/1.1".as_slice()])
        .build()
        .unwrap();

    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n");
    if let Some(t) = token {
        req.push_str(&format!("Authorization: Bearer {t}\r\n"));
    }
    req.push_str("\r\n");
    let req_bytes = req.into_bytes();

    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let tx_err = tx.clone();

    struct ClientHandler {
        buf: Vec<u8>,
        tx: Option<std::sync::mpsc::Sender<String>>,
    }
    impl Handler for ClientHandler {
        fn on_data(&mut self, _c: &Conn<Self>, data: &[u8]) {
            self.buf.extend_from_slice(data);
        }
        fn on_close(&mut self, _c: &Conn<Self>, _err: Option<akio::Error>) {
            if let Some(tx) = self.tx.take() {
                let _ = tx.send(String::from_utf8_lossy(&self.buf).into_owned());
            }
        }
    }

    let engine = Engine::builder().client_threads(1).build().unwrap();
    engine.start().unwrap();
    let acc = Tls::client(
        tls_cfg,
        "localhost",
        akio::fn_acceptor(move |c: &Conn<ClientHandler>| {
            let _ = c.send(&req_bytes);
            ClientHandler {
                buf: Vec::new(),
                tx: Some(tx.clone()),
            }
        }),
    )
    .unwrap();
    engine.dial(addr, acc, move |e| {
        let _ = tx_err.send(format!("ERR: {e}"));
    });
    let raw = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    engine.shutdown();
    engine.wait();

    let (head, resp_body) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse::<u16>().ok())
        .unwrap_or(0);
    (status, resp_body.to_owned())
}

fn json_str(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn json_bool(v: &Value, k: &str) -> bool {
    matches!(v.get(k), Some(Value::Bool(true)))
}

#[test]
fn api_tokens_and_admin_tunnel_lifecycle() {
    let dir = tmp("lifecycle");
    let store_path = dir.join("akit.store");
    let mut st = Store::create(&store_path, "store-pass").unwrap();
    st.write(b"{}".to_vec()).unwrap();
    let store = Arc::new(Mutex::new(st));

    let configs = Configs::new("{}".to_owned(), SOURCE_FILE, 10);
    {
        let st1 = Arc::clone(&store);
        configs
            .use_api_tokens(
                None,
                Box::new(move |data| {
                    st1.lock()
                        .unwrap()
                        .set_section(SECTION_API_TOKENS, data)
                        .map_err(|e| e.to_string())
                }),
            )
            .unwrap();
        let st2 = Arc::clone(&store);
        let st3 = Arc::clone(&store);
        configs.use_admin_tunnel(
            None,
            None,
            Box::new(move |data| {
                st2.lock()
                    .unwrap()
                    .set_section(SECTION_ADMIN_TUNNEL, data)
                    .map_err(|e| e.to_string())
            }),
            Box::new(move |data| {
                st3.lock()
                    .unwrap()
                    .set_section(SECTION_ADMIN_TUNNEL_CERT, data)
                    .map_err(|e| e.to_string())
            }),
        );
    }

    let settings = akit_config::Admin {
        address: "127.0.0.1:0".to_owned(),
        ..akit_config::Admin::default()
    };
    let srv = Server::start(
        &settings,
        configs.clone(),
        Box::new(|_| Ok(())),
        &Options::default(),
    )
    .unwrap();
    let addr = srv.addr();

    // 1. Initially no tokens: enforced == false, enabling tunnel fails with 409 Conflict.
    let (code, body) = http(addr, "GET", "/api-tokens", None, "");
    assert_eq!(code, 200, "{body}");
    let v = akit_config::value::parse(&body).unwrap();
    assert!(json_bool(&v, "store"));
    assert!(!json_bool(&v, "enforced"));

    let (code, body) = http(
        addr,
        "PUT",
        "/admin-api/tunnel",
        None,
        r#"{"enabled":true,"address":"127.0.0.1:0","cert":"self"}"#,
    );
    assert_eq!(code, 409, "tunnel without token must return 409: {body}");

    // 2. Issue an API token -> enforced becomes true immediately; unauthenticated requests get 401.
    let (code, body) = http(
        addr,
        "POST",
        "/api-tokens",
        None,
        r#"{"name":"ops","note":"automation","ttl":"2h"}"#,
    );
    assert_eq!(code, 200, "{body}");
    let issued = akit_config::value::parse(&body).unwrap();
    let bearer = json_str(&issued, "token");
    let token_id = json_str(&issued, "id");
    assert!(bearer.starts_with(akit_admin::apitokens::PREFIX));

    let (code, _) = http(addr, "GET", "/api-tokens", None, "");
    assert_eq!(
        code, 401,
        "unauthenticated request must be rejected once a token exists"
    );

    let (code, body) = http(addr, "GET", "/api-tokens", Some(&bearer), "");
    assert_eq!(code, 200, "{body}");
    let v = akit_config::value::parse(&body).unwrap();
    assert!(json_bool(&v, "enforced"));

    // 3. Patch expiry (clear it).
    let (code, body) = http(
        addr,
        "PATCH",
        &format!("/api-tokens/{token_id}"),
        Some(&bearer),
        r#"{}"#,
    );
    assert_eq!(code, 200, "{body}");

    // 4. Enable admin.tunnel with cert: "self" -> binds TLS listener and returns fingerprint.
    let (code, body) = http(
        addr,
        "PUT",
        "/admin-api/tunnel",
        Some(&bearer),
        r#"{"enabled":true,"address":"127.0.0.1:0","cert":"self"}"#,
    );
    assert_eq!(code, 200, "{body}");
    let state = akit_config::value::parse(&body).unwrap();
    let tun = state.get("tunnel").unwrap();
    assert!(json_bool(tun, "enabled"));
    assert!(json_bool(tun, "running"));
    assert_eq!(json_str(tun, "source"), "store");
    let bound: SocketAddr = json_str(tun, "bound").parse().unwrap();
    let fp = json_str(tun, "fingerprint");
    assert_eq!(fp.len(), 64, "fingerprint should be 64 hex chars: {fp}");

    // 5. GET /status includes the "admin" listener block.
    let (code, body) = http(addr, "GET", "/status", Some(&bearer), "");
    assert_eq!(code, 200, "{body}");
    let status_val = akit_config::value::parse(&body).unwrap();
    assert!(
        status_val.get("admin").is_some(),
        "GET /status missing admin: {body}"
    );

    // 6. Reach the Admin API over the encrypted TLS tunnel: 401 without token, 200 with token.
    let (code, _) = https_pinned(bound, &fp, "GET", "/admin-api", None);
    assert_eq!(code, 401, "tunnel must reject unauthenticated request");

    let (code, body) = https_pinned(bound, &fp, "GET", "/admin-api", Some(&bearer));
    assert_eq!(code, 200, "tunnel must serve authenticated request: {body}");
    assert!(body.contains(&fp));

    // 7. DELETE /admin-api/tunnel reverts to bootstrap (disabled) and stops the tunnel.
    let (code, body) = http(addr, "DELETE", "/admin-api/tunnel", Some(&bearer), "");
    assert_eq!(code, 200, "{body}");
    let state = akit_config::value::parse(&body).unwrap();
    let tun = state.get("tunnel").unwrap();
    assert!(!json_bool(tun, "enabled"));
    assert!(!json_bool(tun, "running"));
    assert_eq!(json_str(tun, "source"), "config");

    // 8. Verify store persisted api_tokens and admin_tunnel_cert sections.
    let (reopened, _) = Store::open(&store_path, "store-pass").unwrap();
    assert!(reopened.section(SECTION_API_TOKENS).is_some());
    assert!(reopened.section(SECTION_ADMIN_TUNNEL_CERT).is_some());
    assert!(reopened.section(SECTION_ADMIN_TUNNEL).is_none());

    // 9. Revoke token -> no longer enforced.
    let (code, body) = http(
        addr,
        "DELETE",
        &format!("/api-tokens/{token_id}"),
        Some(&bearer),
        "",
    );
    assert_eq!(code, 200, "{body}");
    let (code, body) = http(addr, "GET", "/api-tokens", None, "");
    assert_eq!(code, 200, "{body}");
    let v = akit_config::value::parse(&body).unwrap();
    assert!(!json_bool(&v, "enforced"));

    srv.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
}
