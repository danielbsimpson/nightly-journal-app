use std::sync::Arc;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use base64::Engine;
use http_body_util::BodyExt;
use nightly_journal_server::config::Settings;
use nightly_journal_server::router::build_app;
use nightly_journal_server::tls::{TlsMaterial, serve_https};
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio_rustls::TlsConnector;
use tower::ServiceExt;

#[test]
fn root_ca_and_leaf_certificate_are_generated_and_persisted_across_restarts() {
    let dir = TempDir::new().unwrap();

    // First run generates Root CA + leaf cert signed for the .local hostname
    let first = TlsMaterial::load_or_generate(dir.path(), "nightly-journal.local").unwrap();
    assert!(first.ca_cert_pem().contains("BEGIN CERTIFICATE"));
    assert!(first.leaf_cert_pem().contains("BEGIN CERTIFICATE"));
    assert!(!first.ca_cert_der().is_empty());
    assert_eq!(first.hostname(), "nightly-journal.local");

    assert!(dir.path().join("ca-cert.pem").exists());
    assert!(dir.path().join("ca-key.pem").exists());
    assert!(dir.path().join("server-cert.pem").exists());
    assert!(dir.path().join("server-key.pem").exists());

    // Second run with the same hostname reloads the exact same Root CA and leaf cert
    let second = TlsMaterial::load_or_generate(dir.path(), "nightly-journal.local").unwrap();
    assert_eq!(first.ca_cert_pem(), second.ca_cert_pem());
    assert_eq!(first.leaf_cert_pem(), second.leaf_cert_pem());

    // Changing the .local hostname keeps the Root CA intact (no iOS re-trust needed)
    // and re-issues only the leaf certificate for the new hostname.
    let renamed = TlsMaterial::load_or_generate(dir.path(), "studio-journal.local").unwrap();
    assert_eq!(first.ca_cert_pem(), renamed.ca_cert_pem());
    assert_ne!(first.leaf_cert_pem(), renamed.leaf_cert_pem());
    assert_eq!(renamed.hostname(), "studio-journal.local");
}

#[tokio::test]
async fn https_server_completes_rustls_handshake_for_local_hostname_and_rejects_untrusted_client() {
    let dir = TempDir::new().unwrap();
    let journals_dir = dir.path().join("journals");
    let cert_dir = dir.path().join("certs");

    let tls = TlsMaterial::load_or_generate(&cert_dir, "nightly-journal.local").unwrap();
    let server_config = tls.server_config().unwrap();

    let settings = Settings {
        journals_dir,
        tls_cert_dir: cert_dir,
        ..Settings::default()
    };
    let app = build_app(settings).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

    let server_task = tokio::spawn(async move {
        serve_https(listener, app, server_config, async {
            let _ = shutdown_rx.await;
        })
        .await
    });

    // 1. Client trusting the generated Root CA succeeds with SNI = nightly-journal.local
    let mut trusted_roots = RootCertStore::empty();
    trusted_roots
        .add(CertificateDer::from(tls.ca_cert_der().to_vec()))
        .unwrap();
    #[allow(deprecated)]
    let ring_provider = Arc::new(rustls::crypto::ring::default_provider());
    let trusted_client_cfg = ClientConfig::builder_with_provider(Arc::clone(&ring_provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(trusted_roots)
        .with_no_client_auth();

    let connector = TlsConnector::from(Arc::new(trusted_client_cfg));
    let stream = TcpStream::connect(addr).await.unwrap();
    let server_name = ServerName::try_from("nightly-journal.local").unwrap();
    let mut tls_stream = connector.connect(server_name, stream).await.unwrap();

    tls_stream
        .write_all(
            b"GET /health HTTP/1.1\r\nHost: nightly-journal.local\r\nConnection: close\r\n\r\n",
        )
        .await
        .unwrap();
    let mut response = String::new();
    tls_stream.read_to_string(&mut response).await.unwrap();
    assert!(
        response.starts_with("HTTP/1.1 200 OK"),
        "Expected 200 OK over HTTPS, got:\n{response}"
    );
    assert!(response.contains("\"status\""));

    // 2. Client with an empty root store (does not trust the local Root CA) fails the handshake
    let untrusted_client_cfg = ClientConfig::builder_with_provider(ring_provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(RootCertStore::empty())
        .with_no_client_auth();
    let untrusted_connector = TlsConnector::from(Arc::new(untrusted_client_cfg));
    let raw_stream = TcpStream::connect(addr).await.unwrap();
    let untrusted_result = untrusted_connector
        .connect(
            ServerName::try_from("nightly-journal.local").unwrap(),
            raw_stream,
        )
        .await;
    assert!(
        untrusted_result.is_err(),
        "Expected TLS handshake to fail without trusting the generated Root CA"
    );

    let _ = shutdown_tx.send(());
    server_task.await.unwrap().unwrap();
}

#[tokio::test]
async fn setup_endpoints_serve_ios_ca_mobileconfig_and_pem_certificate() {
    let dir = TempDir::new().unwrap();
    let journals_dir = dir.path().join("journals");
    let cert_dir = dir.path().join("certs");

    let settings = Settings {
        journals_dir,
        tls_cert_dir: cert_dir.clone(),
        mdns_hostname: "nightly-journal.local".to_string(),
        ..Settings::default()
    };
    let app = build_app(settings).unwrap();

    // Load the persisted Root CA that the router/app initialized
    let tls = TlsMaterial::load_or_generate(&cert_dir, "nightly-journal.local").unwrap();
    let expected_b64 = base64::engine::general_purpose::STANDARD.encode(tls.ca_cert_der());

    // 1. One-tap iOS .mobileconfig profile download
    let profile_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/setup/ca.mobileconfig")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(profile_resp.status(), StatusCode::OK);
    assert_eq!(
        profile_resp.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/x-apple-aspen-config"
    );
    assert!(
        profile_resp
            .headers()
            .get(header::CONTENT_DISPOSITION)
            .unwrap()
            .to_str()
            .unwrap()
            .contains("nightly-journal-ca.mobileconfig")
    );
    let profile_body = String::from_utf8(
        profile_resp
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert!(profile_body.contains("<!DOCTYPE plist"));
    assert!(profile_body.contains("<string>com.apple.security.root</string>"));
    assert!(profile_body.contains("<string>Configuration</string>"));
    assert!(profile_body.contains(&expected_b64));

    // 2. Raw Root CA certificate download
    let crt_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/setup/ca.crt")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(crt_resp.status(), StatusCode::OK);
    assert_eq!(
        crt_resp.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/x-x509-ca-cert"
    );
    let crt_body = String::from_utf8(
        crt_resp
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();
    assert_eq!(crt_body, tls.ca_cert_pem());

    // 3. Cross-origin CORS preflight + request headers for Tailscale/manual URL override
    let preflight_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::OPTIONS)
                .uri("/entries")
                .header(header::ORIGIN, "https://nightly-journal.local:8000")
                .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                .header(header::ACCESS_CONTROL_REQUEST_HEADERS, "content-type")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(preflight_resp.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        preflight_resp
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .unwrap(),
        "https://nightly-journal.local:8000"
    );
    assert_eq!(
        preflight_resp
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
            .unwrap(),
        "true"
    );

    let cors_health = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/health")
                .header(header::ORIGIN, "https://nightly-journal.local:8000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cors_health.status(), StatusCode::OK);
    assert_eq!(
        cors_health
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .unwrap(),
        "https://nightly-journal.local:8000"
    );

    // 4. Untrusted third-party public origin must NOT be reflected
    let blocked_origin = app
        .oneshot(
            Request::builder()
                .uri("/health")
                .header(header::ORIGIN, "https://evil.example")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(blocked_origin.status(), StatusCode::OK);
    assert!(
        blocked_origin
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .is_none()
    );
}
