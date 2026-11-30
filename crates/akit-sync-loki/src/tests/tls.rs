//! The connection's TLS against an akio TLS server asking for a client certificate: a CA of its
//! own (`ca_file`), the certificate's name (`server_name`), and the client's certificate
//! (`cert_file`, `key_file`) (fit's fibrest `TestTLS`, through the loki sink).

use std::path::PathBuf;
use std::time::Duration;

use akio::tls::{Certificate as TlsCert, PrivateKey as TlsKey, RootCerts, ServerConfig, Tls};
use akio::{Config, Engine, Listener};
use akio_crypto::pkey::PrivateKey;
use akio_http::{Context, HttpConfig, Router, serve_with};
use akio_x509::{Certificate, CertificateParams};
use akit_sync::{Ctx, Sink as _};

use super::{line, load};

fn new_key() -> PrivateKey {
    PrivateKey::P256(akio_crypto::p256::SecretKey::generate().unwrap())
}

struct Pki {
    dir: PathBuf,
    ca: Certificate,
    ca_key: PrivateKey,
}

impl Drop for Pki {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Pki {
    fn new() -> Pki {
        let ca_key = new_key();
        let ca = CertificateParams::ca("akit test ca")
            .self_signed(&ca_key)
            .unwrap();
        let dir = std::env::temp_dir().join(format!("akit-sync-loki-tls-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("ca.pem"), ca.to_pem()).unwrap();
        Pki { dir, ca, ca_key }
    }

    /// A leaf for `names`, written to `<stem>.pem` and `<stem>.key`.
    fn leaf(&self, stem: &str, names: &[&str]) -> (Certificate, PrivateKey) {
        let key = new_key();
        let cert = CertificateParams::new(names.iter().copied())
            .signed_by(&key.public_key(), &self.ca, &self.ca_key)
            .unwrap();
        std::fs::write(self.dir.join(format!("{stem}.pem")), cert.to_pem()).unwrap();
        std::fs::write(self.dir.join(format!("{stem}.key")), key.to_pkcs8_pem()).unwrap();
        (cert, key)
    }
}

/// A Loki over TLS asking for a client certificate: a push answered 204, or 403 when the client
/// sent no certificate.
fn server(p: &Pki) -> Engine {
    let (cert, key) = p.leaf("server", &["localhost"]);
    let mut roots = RootCerts::empty();
    roots
        .add(&TlsCert::from_der(p.ca.as_der().to_vec()))
        .unwrap();
    let scfg = ServerConfig::builder(
        vec![TlsCert::from_der(cert.as_der().to_vec())],
        TlsKey::from_pkcs8_der(key.to_pkcs8_der()),
    )
    .client_auth_optional(roots)
    .build()
    .unwrap();
    let app = Router::new().post("/loki/api/v1/push", |ctx: &mut Context| {
        if ctx.req().peer_certificates.is_some() {
            ctx.text(204, "");
        } else {
            ctx.text(403, "no certificate");
        }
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

#[test]
fn tls() {
    let p = Pki::new();
    let e = server(&p);
    let url = format!("https://127.0.0.1:{}", e.local_addrs()[0].port());
    p.leaf("client", &["alice"]);
    let (ca, cert, key) = (
        p.dir.join("ca.pem"),
        p.dir.join("client.pem"),
        p.dir.join("client.key"),
    );
    // The CA, the name and the client's certificate: pushed.
    let s = load(&format!(
        r#"{{"urls": [{url:?}], "ca_file": {ca:?}, "server_name": "localhost", "cert_file": {cert:?}, "key_file": {key:?}}}"#
    ))
    .unwrap();
    s.write(&Ctx::new(), &[line("/a", 1, "x")]).unwrap();
    s.test(&Ctx::new()).unwrap();
    // No client certificate: refused, which the pipeline tries again.
    let s = load(&format!(
        r#"{{"urls": [{url:?}], "ca_file": {ca:?}, "server_name": "localhost"}}"#
    ))
    .unwrap();
    let err = s.write(&Ctx::new(), &[line("/a", 1, "x")]).unwrap_err();
    assert!(!err.permanent && err.error.contains("403"), "{err}");
    // An unknown CA, or another name: the handshake fails, which is tried again.
    for params in [
        format!(r#"{{"urls": [{url:?}], "timeout": "5s"}}"#),
        format!(r#"{{"urls": [{url:?}], "ca_file": {ca:?}, "server_name": "h.example"}}"#),
    ] {
        let s = load(&params).unwrap();
        let err = s.write(&Ctx::new(), &[line("/a", 1, "x")]).unwrap_err();
        assert!(
            !err.permanent && err.error.contains("127.0.0.1:"),
            "{params}: {err}"
        );
    }
    e.shutdown();
    e.wait();
}
