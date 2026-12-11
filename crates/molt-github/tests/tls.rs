//! A TLS certificate the OS does not trust is explained and never retried
//! (git-updater: "a TLS certificate error is explained and not retried").
//!
//! The server presents a self-signed certificate that is in no trust store, which is what a
//! TLS-inspecting proxy whose root isn't installed looks like. The client verifies through
//! `rustls-platform-verifier`, so this also shows that the platform verifier is in use.
//! The other half of the EDR story, a root CA that *is* installed in the OS store, can only
//! be shown on a machine with such a root; CI cannot (see the PR notes).

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::*;
use molt_core::release::ReleaseQuery;
use molt_core::{MoltError, RepoRef};
use molt_github::ReleaseSource;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};

#[tokio::test]
async fn an_untrusted_certificate_is_flagged_and_not_retried() {
    let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_owned()]).expect("cert");
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der()));
    let config = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(vec![cert.cert.der().clone()], key)
        .expect("server config");
    let acceptor = TlsAcceptor::from(Arc::new(config));

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let accepts = Arc::new(AtomicUsize::new(0));
    let counter = accepts.clone();
    tokio::spawn(async move {
        loop {
            let Ok((sock, _)) = listener.accept().await else {
                return;
            };
            counter.fetch_add(1, Ordering::SeqCst);
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                // The handshake fails on the client's side; if it ever succeeded, answer.
                if let Ok(mut tls) = acceptor.accept(sock).await {
                    let _ = tls
                        .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}")
                        .await;
                }
            });
        }
    });

    let err = client(&format!("https://{addr}"))
        .latest_release(&RepoRef::new("o", "r"), &ReleaseQuery::default())
        .await
        .unwrap_err();
    let MoltError::Network {
        host,
        tls_untrusted,
        detail,
    } = err
    else {
        panic!("expected Network, got {err:?}");
    };
    assert_eq!(host, addr.to_string());
    assert!(tls_untrusted, "not flagged as untrusted: {detail}");
    // Never retried: one connection only.
    assert_eq!(accepts.load(Ordering::SeqCst), 1);
}
