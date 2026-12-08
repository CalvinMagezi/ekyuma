//! The TLS path against a local server with a throwaway certificate authority.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Arc;
use std::thread;

use ekyuma_connect::{Connector, FetchError, FixedClock};
use ekyuma_net::{Door, Policy, StaticResolver};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    #[allow(deprecated)]
    Arc::new(rustls::crypto::ring::default_provider())
}

/// A server for `localhost` signed by a fresh authority. Returns the port and the authority's DER.
fn tls_server(name: &str) -> (u16, CertificateDer<'static>) {
    let ca_key = rcgen::KeyPair::generate().unwrap();
    let mut ca_params = rcgen::CertificateParams::new(Vec::new()).unwrap();
    ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    let ca = ca_params.self_signed(&ca_key).unwrap();

    let leaf_key = rcgen::KeyPair::generate().unwrap();
    let leaf_params = rcgen::CertificateParams::new(vec![name.to_owned()]).unwrap();
    let issuer = rcgen::Issuer::new(ca_params, ca_key);
    let leaf = leaf_params.signed_by(&leaf_key, &issuer).unwrap();

    let config = ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![leaf.der().clone()],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.serialize_der())),
        )
        .unwrap();
    let config = Arc::new(config);

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for tcp in listener.incoming().flatten() {
            let conn = ServerConnection::new(config.clone()).unwrap();
            let mut tls = StreamOwned::new(conn, tcp);
            let mut buf = [0u8; 4096];
            let Ok(n) = tls.read(&mut buf) else { continue };
            if n == 0 {
                continue;
            }
            let body = "secure hello";
            let _ = write!(
                tls,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = tls.flush();
            tls.conn.send_close_notify();
            let _ = tls.flush();
        }
    });
    (port, ca.der().clone())
}

fn door(port: u16) -> Door<StaticResolver> {
    let policy = Policy::listed()
        .allow_private(&format!("https://localhost:{port}"))
        .unwrap();
    Door::new(
        policy,
        StaticResolver::new().with("localhost", &["127.0.0.1"]),
        0,
    )
}

#[test]
fn https_works_when_the_authority_is_trusted() {
    let (port, ca) = tls_server("localhost");
    let c = Connector::with_extra_roots(&[ca]).unwrap();
    let (resp, _) = c
        .get(
            &mut door(port),
            &format!("https://localhost:{port}/"),
            &FixedClock::at(0),
        )
        .unwrap();
    assert_eq!(resp.body, b"secure hello");
}

#[test]
fn an_unknown_authority_is_refused() {
    let (port, _ca) = tls_server("localhost");
    let c = Connector::new().unwrap();
    let r = c.get(
        &mut door(port),
        &format!("https://localhost:{port}/"),
        &FixedClock::at(0),
    );
    assert!(matches!(r, Err(FetchError::Tls(_))), "{r:?}");
}

#[test]
fn a_certificate_for_another_name_is_refused() {
    let (port, ca) = tls_server("not-localhost.example.com");
    let c = Connector::with_extra_roots(&[ca]).unwrap();
    let r = c.get(
        &mut door(port),
        &format!("https://localhost:{port}/"),
        &FixedClock::at(0),
    );
    assert!(matches!(r, Err(FetchError::Tls(_))), "{r:?}");
}
