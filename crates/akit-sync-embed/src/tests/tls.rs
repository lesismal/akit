//! llm.proxy's API over TLS (fit's TestLLMProxy, its TLS part): the transform calls it on
//! loopback with the certificate of `llm.proxy.api.cert_file` pinned, the file's junk before it
//! skipped; another certificate is refused in the handshake.

use std::path::PathBuf;
use std::time::Duration;

use akio::tls::{Certificate as TlsCert, PrivateKey as TlsKey, ServerConfig, Tls};
use akio::{Config, Engine, Listener};
use akio_crypto::pkey::PrivateKey;
use akio_http::{Context, HttpConfig, Router, serve_with};
use akio_x509::{Certificate, CertificateParams};
use akit_config::sync::EmbedProxy;
use akit_sync::{Op, Value};

use super::{conf, f, make, rec, run, vec_of};

fn new_key() -> PrivateKey {
    PrivateKey::P256(akio_crypto::p256::SecretKey::generate().unwrap())
}

/// A self-signed certificate for `names` and its key.
fn self_signed(names: &[&str]) -> (Certificate, PrivateKey) {
    let key = new_key();
    let cert = CertificateParams::new(names.iter().copied())
        .self_signed(&key)
        .unwrap();
    (cert, key)
}

/// An embeddings API over TLS with `cert`, answering every request one vector, `[1, 2]`.
fn server(cert: &Certificate, key: &PrivateKey) -> Engine {
    let scfg = ServerConfig::builder(
        vec![TlsCert::from_der(cert.as_der().to_vec())],
        TlsKey::from_pkcs8_der(key.to_pkcs8_der()),
    )
    .build()
    .unwrap();
    let app = Router::new().post("/v1/embeddings", |ctx: &mut Context| {
        ctx.text(200, r#"{"data":[{"index":0,"embedding":[1,2]}]}"#);
    });
    let mut cfg = Config::default();
    cfg.shutdown_timeout = Duration::from_millis(500);
    let e = Engine::builder()
        .config(cfg)
        .listen(
            Listener::tcp("127.0.0.1:0".parse().unwrap())
                .threads(1)
                .serve(Tls::server(scfg, serve_with(HttpConfig::default(), app))),
        )
        .build()
        .unwrap();
    e.start().unwrap();
    e
}

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn pinned() {
    let dir = Dir(std::env::temp_dir().join(format!("akit-sync-embed-tls-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let (cert, key) = self_signed(&["llm.proxy.example"]);
    let e = server(&cert, &key);
    let port = e.local_addrs()[0].port();
    let pem = dir.0.join("cert.pem");
    let mut text = b"junk\n".to_vec();
    text.extend_from_slice(cert.to_pem().as_bytes());
    std::fs::write(&pem, text).unwrap();
    let mut p = conf(r#"{"url": "http://x", "model": "m", "fields": ["t"]}"#, "").unwrap();
    p.url.clear();
    p.proxy = Some(EmbedProxy {
        address: format!(":{port}"),
        cert_file: pem.display().to_string(),
    });
    let mut t = make(&p).unwrap();
    let r = rec(Op::Insert, vec![f("t", Value::String("tls".into()))]);
    let (out, errs, res) = run(&mut t, std::slice::from_ref(&r));
    assert!(res.is_ok() && errs.is_empty(), "{res:?} {errs:?}");
    assert_eq!(vec_of(out[0].as_ref().unwrap(), "embedding"), [1.0, 2.0]);
    // Another certificate pinned: the handshake fails.
    let (other, _) = self_signed(&["llm.proxy.example"]);
    let pem2 = dir.0.join("other.pem");
    std::fs::write(&pem2, other.to_pem()).unwrap();
    p.proxy = Some(EmbedProxy {
        address: format!("127.0.0.1:{port}"),
        cert_file: pem2.display().to_string(),
    });
    p.attempts = 1;
    let mut t = make(&p).unwrap();
    let (out, errs, res) = run(&mut t, std::slice::from_ref(&r));
    assert!(res.is_ok() && out[0].is_none(), "{res:?}");
    assert!(errs[&0].contains("127.0.0.1:"), "{errs:?}");
    e.shutdown();
    e.wait();
}
