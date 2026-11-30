//! Writes over TLS checked against a CA file and a server name, with a session token, through an
//! engine given to the connector (fit's `TestTLSAndSessionToken`), against an akio TLS server
//! standing in for S3; the certificate checked against another name, or against the system's
//! roots, refused.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use akio::tls::{Certificate as TlsCert, PrivateKey as TlsKey, ServerConfig, Tls};
use akio::{Config, Engine, Listener};
use akio_crypto::pkey::PrivateKey;
use akio_http::{Context, HttpConfig, Router, serve_with};
use akio_x509::CertificateParams;
use akit_sync::{Ctx, Registry, Sink};

use super::{TempDir, env, lines, lock, sink_conf};
use crate::S3Sink;

fn new_key() -> PrivateKey {
    PrivateKey::P256(akio_crypto::p256::SecretKey::generate().unwrap())
}

/// S3 over TLS for `localhost`: a `PUT` answered 200, its session token kept.
fn server(dir: &TempDir, tokens: Arc<Mutex<Vec<String>>>) -> (Engine, String) {
    let ca_key = new_key();
    let ca = CertificateParams::ca("akit test ca")
        .self_signed(&ca_key)
        .unwrap();
    std::fs::write(dir.join("ca.pem"), ca.to_pem()).unwrap();
    let key = new_key();
    let cert = CertificateParams::new(["localhost"])
        .signed_by(&key.public_key(), &ca, &ca_key)
        .unwrap();
    let scfg = ServerConfig::builder(
        vec![TlsCert::from_der(cert.as_der().to_vec())],
        TlsKey::from_pkcs8_der(key.to_pkcs8_der()),
    )
    .build()
    .unwrap();
    let app = Router::new()
        .put("/*key", move |ctx: &mut Context| {
            let t = ctx
                .req()
                .headers
                .get("x-amz-security-token")
                .unwrap_or_default()
                .to_owned();
            lock(&tokens).push(t);
            ctx.text(200, "");
        })
        .fallback(|ctx: &mut Context| {
            ctx.text(
                200,
                "<ListBucketResult><IsTruncated>false</IsTruncated></ListBucketResult>",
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
    let url = format!("https://127.0.0.1:{}", e.local_addrs()[0].port());
    (e, url)
}

#[test]
fn tls_and_session_token() {
    let dir = TempDir::new();
    let tokens = Arc::new(Mutex::new(Vec::new()));
    let (e, url) = server(&dir, Arc::clone(&tokens));
    let ca = dir.join("ca.pem");
    // A client engine of the role's, given through the registry.
    let mut cfg = Config::default();
    cfg.shutdown_timeout = Duration::from_millis(500);
    let client = Arc::new(
        Engine::builder()
            .client_threads(1)
            .config(cfg)
            .build()
            .unwrap(),
    );
    client.start().unwrap();
    let reg = Registry::standard().engine(Arc::clone(&client));
    let s = S3Sink::with_env(
        &sink_conf(&format!(
            r#"{{"endpoint": {url:?}, "bucket": "logs", "access_key_id": "AKFIT", "secret_access_key_env": "AKIT_TEST_S3_SECRET", "ca_file": {ca:?}, "server_name": "localhost", "session_token_env": "AKIT_TEST_S3_TOKEN", "timeout": "30s", "addressing": "path"}}"#
        ))
        .unwrap(),
        &reg,
        &env,
    )
    .unwrap();
    s.write(&Ctx::new(), &lines(0, 3)).unwrap();
    assert_eq!(*lock(&tokens), ["tok"]);
    assert!(s.parallel_writes());
    assert_eq!(s.conn().timeout(), Duration::from_secs(30));
    s.test(&Ctx::new()).unwrap();
    // The certificate checked against another name, or against the system's roots: refused.
    for params in [
        format!(
            r#"{{"endpoint": {url:?}, "bucket": "logs", "ca_file": {ca:?}, "server_name": "s3.example"}}"#
        ),
        format!(r#"{{"endpoint": {url:?}, "bucket": "logs", "server_name": "localhost"}}"#),
    ] {
        let s =
            S3Sink::with_env(&sink_conf(&params).unwrap(), &Registry::standard(), &env).unwrap();
        let err = s.write(&Ctx::new(), &lines(0, 1)).unwrap_err();
        assert!(err.error.contains("127.0.0.1:"), "{params}: {err}");
    }
    drop(s);
    client.shutdown();
    client.wait();
    e.shutdown();
    e.wait();
}
