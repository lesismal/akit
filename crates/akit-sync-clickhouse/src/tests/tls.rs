//! The TLS options against an akio TLS server standing in for ClickHouse's HTTPS interface: a
//! CA of its own (`ca_file`), the certificate's name (`server_name`), and a client certificate
//! (`cert_file`, `key_file`) the server asks for. fit checks the files' refusals only; these
//! run the handshakes.

use std::sync::Arc;
use std::time::Duration;

use akio::tls::{Certificate as TlsCert, PrivateKey as TlsKey, RootCerts, ServerConfig, Tls};
use akio::{Config, Engine, Listener};
use akio_crypto::pkey::PrivateKey;
use akio_http::{Context, HttpConfig, Router, serve_with};
use akio_x509::{Certificate, CertificateParams};
use akit_sync::{Ctx, Op, Sink};

use super::{TempDir, load_sink, rec};

fn new_key() -> PrivateKey {
    PrivateKey::P256(akio_crypto::p256::SecretKey::generate().unwrap())
}

/// A self-signed certificate for `akit` and its key, written to `c.pem` and `k.pem` (fit's
/// `writeCert`).
pub(crate) fn write_self_signed(dir: &TempDir) -> (String, String) {
    let key = new_key();
    let cert = CertificateParams::ca("akit").self_signed(&key).unwrap();
    let (c, k) = (dir.join("c.pem"), dir.join("k.pem"));
    std::fs::write(&c, cert.to_pem()).unwrap();
    std::fs::write(&k, key.to_pkcs8_pem()).unwrap();
    (c, k)
}

struct Pki {
    dir: TempDir,
    ca: Certificate,
    ca_key: PrivateKey,
}

impl Pki {
    fn new() -> Pki {
        let ca_key = new_key();
        let ca = CertificateParams::ca("akit test ca")
            .self_signed(&ca_key)
            .unwrap();
        let dir = TempDir::new();
        std::fs::write(dir.join("ca.pem"), ca.to_pem()).unwrap();
        Pki { dir, ca, ca_key }
    }

    /// A leaf for `names`, written to `<stem>.pem` and `<stem>.key`.
    fn leaf(&self, stem: &str, names: &[&str]) -> (Certificate, PrivateKey) {
        let key = new_key();
        let cert = CertificateParams::new(names.iter().copied())
            .signed_by(&key.public_key(), &self.ca, &self.ca_key)
            .unwrap();
        std::fs::write(self.dir.join(&format!("{stem}.pem")), cert.to_pem()).unwrap();
        std::fs::write(self.dir.join(&format!("{stem}.key")), key.to_pkcs8_pem()).unwrap();
        (cert, key)
    }
}

/// ClickHouse over TLS, asking for a client certificate: every query answered `1`, refused
/// (516, authentication failed) when the client sent no certificate.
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
    let app = Router::new().post("/", |ctx: &mut Context| {
        if ctx.req().peer_certificates.is_some() {
            ctx.text(200, "1\n");
        } else {
            ctx.text(403, "Code: 516. DB::Exception: no certificate");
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
fn tls_options() {
    let p = Pki::new();
    let e = server(&p);
    let url = format!("https://127.0.0.1:{}", e.local_addrs()[0].port());
    p.leaf("client", &["alice"]);
    let (ca, cert, key) = (
        p.dir.join("ca.pem"),
        p.dir.join("client.pem"),
        p.dir.join("client.key"),
    );
    // The CA, the name and the client's certificate: answered.
    let s = load_sink(&format!(
        r#"{{"urls": [{url:?}], "ca_file": {ca:?}, "server_name": "localhost", "cert_file": {cert:?}, "key_file": {key:?}}}"#
    ))
    .unwrap();
    s.test(&Ctx::new()).unwrap();
    // No client certificate: the server refuses the query, and the write is retried.
    let s = load_sink(&format!(
        r#"{{"urls": [{url:?}], "ca_file": {ca:?}, "server_name": "localhost"}}"#
    ))
    .unwrap();
    let err = s
        .write(&Ctx::new(), &[Arc::new(rec(1, Op::Insert, 1, "a"))])
        .unwrap_err();
    assert!(!err.permanent && err.error.contains("403"), "{err}");
    // The certificate checked against another name, or against the system's roots: refused.
    for params in [
        format!(r#"{{"urls": [{url:?}], "ca_file": {ca:?}, "server_name": "ch.example"}}"#),
        format!(r#"{{"urls": [{url:?}], "server_name": "localhost"}}"#),
    ] {
        let s = load_sink(&params).unwrap();
        let err = s.test(&Ctx::new()).unwrap_err();
        assert!(err.contains("127.0.0.1:"), "{params}: {err}");
    }
    e.shutdown();
    e.wait();
}
