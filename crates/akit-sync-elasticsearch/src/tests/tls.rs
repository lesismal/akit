//! The TLS options against an akio TLS server standing in for a cluster with security on: a CA
//! of its own (`ca_file`), the certificate's name (`server_name`), and a client certificate
//! (`cert_file`, `key_file`) the cluster asks for. fit checks the files' refusals only; these
//! run the handshakes.

use std::sync::Arc;
use std::time::Duration;

use akio::tls::{Certificate as TlsCert, PrivateKey as TlsKey, RootCerts, ServerConfig, Tls};
use akio::{Config, Engine, Listener};
use akio_crypto::pkey::PrivateKey;
use akio_http::{Context, HttpConfig, Router, serve_with};
use akio_x509::{Certificate, CertificateParams};
use akit_sync::{Ctx, Op, Registry, Sink};

use super::{TempDir, conf, env, rec};
use crate::ElasticsearchSink;

fn new_key() -> PrivateKey {
    PrivateKey::P256(akio_crypto::p256::SecretKey::generate().unwrap())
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

/// A cluster over TLS, asking for a client certificate: its root, and a `_bulk` that takes one
/// item, refused (403) when the client sent no certificate.
fn cluster(p: &Pki) -> Engine {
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
    let app = Router::new()
        .get("/", |ctx: &mut Context| {
            ctx.text(
                200,
                r#"{"version": {"number": "2.19.3", "distribution": "opensearch"}}"#,
            );
        })
        .post("/_bulk", |ctx: &mut Context| {
            let st = if ctx.req().peer_certificates.is_some() {
                201
            } else {
                403
            };
            ctx.text(
                200,
                format!(r#"{{"errors": false, "items": [{{"index": {{"status": {st}}}}}]}}"#),
            );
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

fn sink(params: &str) -> Result<ElasticsearchSink, String> {
    let c = conf(params)?;
    let mut s = ElasticsearchSink::with_env(&c, &Registry::standard(), &env)?;
    s.backoff = (Duration::from_millis(1), Duration::from_millis(5));
    Ok(s)
}

fn write(s: &ElasticsearchSink) -> Result<(), akit_sync::WriteError> {
    s.write(&Ctx::new(), &[Arc::new(rec(Op::Insert, 1, "a"))])
}

#[test]
fn tls_options() {
    let p = Pki::new();
    let e = cluster(&p);
    let url = format!("https://127.0.0.1:{}", e.local_addrs()[0].port());
    p.leaf("client", &["alice"]);
    let (ca, cert, key) = (
        p.dir.join("ca.pem"),
        p.dir.join("client.pem"),
        p.dir.join("client.key"),
    );
    // The CA, the name and the client's certificate: written.
    let s = sink(&format!(
        r#"{{"urls": [{url:?}], "ca_file": {ca:?}, "server_name": "localhost", "cert_file": {cert:?}, "key_file": {key:?}}}"#
    ))
    .unwrap();
    write(&s).unwrap();
    assert!(s.conn().info(&Ctx::new()).unwrap().open_search());
    // No client certificate: the cluster refuses the item, for good.
    let s = sink(&format!(
        r#"{{"urls": [{url:?}], "ca_file": {ca:?}, "server_name": "localhost"}}"#
    ))
    .unwrap();
    let err = write(&s).unwrap_err();
    assert!(err.permanent && err.error.contains("(403)"), "{err}");
    // The certificate checked against another name, or against the system's roots: refused.
    for params in [
        format!(r#"{{"urls": [{url:?}], "ca_file": {ca:?}, "server_name": "es.example"}}"#),
        format!(r#"{{"urls": [{url:?}], "server_name": "localhost"}}"#),
    ] {
        let s = sink(&params).unwrap();
        let err = write(&s).unwrap_err();
        assert_eq!(err.index, None, "{params}: {err}");
        assert!(!err.permanent, "{params}: {err}");
        assert!(err.error.contains("127.0.0.1:"), "{params}: {err}");
    }
    // A key that is not the certificate's.
    p.leaf("other", &["bob"]);
    let other = p.dir.join("other.key");
    let r = sink(&format!(
        r#"{{"urls": [{url:?}], "ca_file": {ca:?}, "server_name": "localhost", "cert_file": {cert:?}, "key_file": {other:?}}}"#
    ));
    if let Ok(s) = r {
        // akio may take the pair and fail the handshake instead.
        assert!(write(&s).is_err());
    }
    e.shutdown();
    e.wait();
}
