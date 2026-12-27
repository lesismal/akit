//! End-to-end tests for the `websockify` handler: handshake enforcement (426), Origin & token
//! checks (403), and bidirectional WebSocket ↔ TCP relay in both `binary` and `base64`
//! subprotocol modes.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use akio::Engine;
use akio_http::ws::client::{DialOptions, dial};
use akio_http::ws::{MessageRef, WsHandler, WsSender};
use akit_runtime::upstream::EngineSlot;
use akit_runtime::{Env, GraphCell, HandlerParams, Registry, compile};

fn start_tcp_echo() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            thread::spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n) = stream.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    if stream.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            });
        }
    });
    addr
}

struct Server {
    engine: Arc<Engine>,
    addr: SocketAddr,
}

impl Drop for Server {
    fn drop(&mut self) {
        akit_listener::shutdown(&self.engine, Duration::from_secs(5));
    }
}

fn start_server(json: &str) -> Server {
    let config = akit_config::from_json(json, None).unwrap_or_else(|e| panic!("{json}: {e}"));
    let registry: Registry<HandlerParams> = Registry::new(&[akit_handler::MODULES]).unwrap();
    let slot = EngineSlot::new();
    let cell = GraphCell::new(compile(&config, &registry, &Env::new(slot.clone())).unwrap());
    let mut o = akit_listener::Options::default();
    o.shutdown_timeout = Duration::from_secs(2);
    let engine = Arc::new(akit_listener::engine(&cell, &o).unwrap());
    engine.start().unwrap();
    assert!(slot.set(engine.clone()));
    let addr = engine.local_addrs()[0];
    Server { engine, addr }
}

fn raw_http(addr: SocketAddr, req: &str) -> String {
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    s.write_all(req.as_bytes()).unwrap();
    let mut buf = [0u8; 4096];
    let n = s.read(&mut buf).unwrap();
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

struct RecvHandler {
    open_tx: Option<mpsc::Sender<WsSender>>,
    msg_tx: mpsc::Sender<(bool, Vec<u8>)>,
}

impl WsHandler for RecvHandler {
    fn on_open(&mut self, ws: &WsSender) {
        if let Some(tx) = self.open_tx.take() {
            let _ = tx.send(ws.clone());
        }
    }

    fn on_message_ref(&mut self, _ws: &WsSender, msg: MessageRef<'_>) {
        let is_text = matches!(msg, MessageRef::Text(_));
        let _ = self.msg_tx.send((is_text, msg.as_bytes().to_vec()));
    }
}

#[test]
fn websockify_binary_base64_and_guards() {
    let echo_addr = start_tcp_echo();
    let cfg = format!(
        r#"{{
            "listeners": [{{"name": "w", "address": "127.0.0.1:0", "protocols": ["http/1.1"]}}],
            "routes": [
                {{
                    "match": {{"path": ["/ws"]}},
                    "handler": {{
                        "module": "websockify",
                        "params": {{
                            "tokens": {{"desk1": "{echo_addr}"}},
                            "token_param": "tok",
                            "origins": ["https://allowed.example"]
                        }}
                    }}
                }}
            ]
        }}"#
    );
    let server = start_server(&cfg);
    let addr = server.addr;

    // 1. Plain GET without WebSocket upgrade -> 426 Upgrade Required.
    let resp = raw_http(
        addr,
        &format!("GET /ws?tok=desk1 HTTP/1.1\r\nHost: {addr}\r\n\r\n"),
    );
    assert!(resp.starts_with("HTTP/1.1 426"), "expected 426, got {resp}");
    assert!(
        resp.to_ascii_lowercase()
            .contains("sec-websocket-version: 13")
    );

    // 2. Disallowed Origin -> 403 Forbidden.
    let resp = raw_http(
        addr,
        &format!(
            "GET /ws?tok=desk1 HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\nOrigin: https://evil.example\r\n\r\n"
        ),
    );
    assert!(resp.starts_with("HTTP/1.1 403"), "expected 403, got {resp}");

    // 3. Unknown token -> 403 Forbidden.
    let resp = raw_http(
        addr,
        &format!(
            "GET /ws?tok=wrong HTTP/1.1\r\nHost: {addr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\nOrigin: https://allowed.example\r\n\r\n"
        ),
    );
    assert!(resp.starts_with("HTTP/1.1 403"), "expected 403, got {resp}");

    // 4. Binary mode WebSocket ↔ TCP echo.
    let (open_tx, open_rx) = mpsc::channel();
    let (msg_tx, msg_rx) = mpsc::channel();
    let mut opts = DialOptions::default();
    opts.protocols = vec!["binary".into()];
    opts.headers = vec![("Origin".into(), "https://allowed.example".into())];
    dial(
        &server.engine,
        &format!("ws://{addr}/ws?tok=desk1"),
        &opts,
        RecvHandler {
            open_tx: Some(open_tx),
            msg_tx,
        },
        |e| panic!("binary ws dial failed: {e}"),
    );
    let ws = open_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    assert_eq!(ws.subprotocol().as_deref(), Some("binary"));
    ws.send_binary(b"hello websockify").unwrap();
    let (is_text, echoed) = msg_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    assert!(!is_text);
    assert_eq!(echoed, b"hello websockify");
    ws.close(1000, "");

    // 5. Base64 mode WebSocket ↔ TCP echo ("hi!" == "aGkh").
    let (open_tx, open_rx) = mpsc::channel();
    let (msg_tx, msg_rx) = mpsc::channel();
    let mut opts = DialOptions::default();
    opts.protocols = vec!["base64".into()];
    opts.headers = vec![("Origin".into(), "https://allowed.example".into())];
    dial(
        &server.engine,
        &format!("ws://{addr}/ws?tok=desk1"),
        &opts,
        RecvHandler {
            open_tx: Some(open_tx),
            msg_tx,
        },
        |e| panic!("base64 ws dial failed: {e}"),
    );
    let ws = open_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    assert_eq!(ws.subprotocol().as_deref(), Some("base64"));
    ws.send_text("aGkh").unwrap();
    let (is_text, echoed) = msg_rx.recv_timeout(Duration::from_secs(3)).unwrap();
    assert!(is_text);
    assert_eq!(echoed, b"aGkh");
    ws.close(1000, "");
}
