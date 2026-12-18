use std::fs;
use std::net::SocketAddr;
use std::sync::{Arc, RwLock};

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Method, Request, StatusCode, header};
use chrono::{DateTime, Duration, Utc};
use nightly_journal_server::auth::hash_token;
use nightly_journal_server::config::Settings;
use nightly_journal_server::router::{Clock, build_app, build_app_with_supervisor_clock_and_tls};
use nightly_journal_server::tls::{TlsMaterial, serve_https};
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio_rustls::TlsConnector;
use tower::ServiceExt;

struct RawHttpResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl RawHttpResponse {
    fn header_values(&self, name: &str) -> Vec<&str> {
        self.headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
            .collect()
    }

    fn json(&self) -> Value {
        serde_json::from_str(&self.body)
            .unwrap_or_else(|err| panic!("Invalid JSON body ({err}):\n{}", self.body))
    }
}

fn build_tls_connector(tls: &TlsMaterial) -> TlsConnector {
    let mut trusted_roots = RootCertStore::empty();
    trusted_roots
        .add(CertificateDer::from(tls.ca_cert_der().to_vec()))
        .unwrap();
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let client_cfg = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(trusted_roots)
        .with_no_client_auth();
    TlsConnector::from(Arc::new(client_cfg))
}

async fn https_request(
    connector: &TlsConnector,
    addr: SocketAddr,
    sni: &str,
    method: &str,
    path: &str,
    host_header: &str,
    extra_headers: &[(&str, &str)],
    body: Option<&str>,
) -> RawHttpResponse {
    let stream = TcpStream::connect(addr).await.unwrap();
    let server_name = ServerName::try_from(sni.to_string()).unwrap();
    let mut tls_stream = connector.connect(server_name, stream).await.unwrap();

    let payload = body.unwrap_or("");
    let mut raw =
        format!("{method} {path} HTTP/1.1\r\nHost: {host_header}\r\nConnection: close\r\n");
    for (k, v) in extra_headers {
        raw.push_str(&format!("{k}: {v}\r\n"));
    }
    if body.is_some() {
        raw.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            payload.len()
        ));
    }
    raw.push_str("\r\n");
    raw.push_str(payload);

    tls_stream.write_all(raw.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    tls_stream.read_to_end(&mut buf).await.unwrap();
    let response_text = String::from_utf8(buf).unwrap();

    let (head, body_raw) = response_text
        .split_once("\r\n\r\n")
        .unwrap_or_else(|| panic!("Malformed HTTP response:\n{response_text}"));
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap();
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let mut headers = Vec::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }

    let is_chunked = headers.iter().any(|(k, v)| {
        k.eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked")
    });
    let body = if is_chunked {
        decode_chunked_body(body_raw)
    } else {
        body_raw.to_string()
    };

    RawHttpResponse {
        status,
        headers,
        body,
    }
}

fn decode_chunked_body(raw: &str) -> String {
    let mut out = String::new();
    let mut rest = raw;
    while let Some((size_hex, after_size)) = rest.split_once("\r\n") {
        let size = usize::from_str_radix(size_hex.trim(), 16).unwrap_or(0);
        if size == 0 {
            break;
        }
        out.push_str(&after_size[..size]);
        rest = &after_size[size + 2..];
    }
    out
}

#[tokio::test]
async fn https_qr_pairing_one_time_use_cookie_bearer_auth_and_immediate_revocation() {
    let dir = TempDir::new().unwrap();
    let journals_dir = dir.path().join("journals");
    let cert_dir = dir.path().join("certs");

    let now_lock = Arc::new(RwLock::new(Utc::now()));
    let clock_ref = Arc::clone(&now_lock);
    let clock: Clock = Arc::new(move || *clock_ref.read().unwrap());

    let tls = Arc::new(TlsMaterial::load_or_generate(&cert_dir, "nightly-journal.local").unwrap());
    let server_config = tls.server_config().unwrap();

    let settings = Settings {
        journals_dir: journals_dir.clone(),
        tls_cert_dir: cert_dir,
        mdns_hostname: "nightly-journal.local".to_string(),
        pairing_token_ttl_secs: 300,
        ..Settings::default()
    };
    let (app, supervisor) =
        build_app_with_supervisor_clock_and_tls(settings, clock, Some(Arc::clone(&tls))).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

    let server_task = tokio::spawn(async move {
        serve_https(listener, app, server_config, async {
            let _ = shutdown_rx.await;
        })
        .await
    });

    let connector = build_tls_connector(&tls);
    let local_host = format!("localhost:{}", addr.port());
    let lan_host = format!("nightly-journal.local:{}", addr.port());

    // 1. Loopback localhost can access the minimal admin UI and admin status
    let admin_html = https_request(
        &connector,
        addr,
        "localhost",
        "GET",
        "/admin",
        &local_host,
        &[],
        None,
    )
    .await;
    assert_eq!(admin_html.status, 200);
    assert!(admin_html.body.contains("Laptop Admin"));
    assert!(admin_html.body.contains("/setup/ca.mobileconfig"));
    assert!(admin_html.body.contains("Generate QR Pairing Code"));

    let admin_status = https_request(
        &connector,
        addr,
        "localhost",
        "GET",
        "/admin/api/status",
        &local_host,
        &[],
        None,
    )
    .await;
    assert_eq!(admin_status.status, 200);
    assert_eq!(
        admin_status.json()["mdns_hostname"],
        "nightly-journal.local"
    );

    // 2. Remote/LAN clients cannot access localhost-only admin routes
    for (method, path) in [
        ("GET", "/admin"),
        ("GET", "/admin/api/status"),
        ("POST", "/admin/api/pairing-tokens"),
        ("GET", "/admin/api/devices"),
    ] {
        let lan_admin = https_request(
            &connector,
            addr,
            "nightly-journal.local",
            method,
            path,
            &lan_host,
            &[],
            if method == "POST" { Some("{}") } else { None },
        )
        .await;
        assert_eq!(
            lan_admin.status, 403,
            "Expected 403 on LAN {method} {path}, got {}",
            lan_admin.status
        );
        assert_eq!(lan_admin.json()["error"]["code"], "LOCALHOST_ONLY");
    }

    // 3. Unauthenticated LAN requests to journal REST API are rejected with 401
    for path in [
        "/entries",
        "/prompts",
        "/tags",
        "/insights",
        "/weekly-reviews/settings",
    ] {
        let unauth = https_request(
            &connector,
            addr,
            "nightly-journal.local",
            "GET",
            path,
            &lan_host,
            &[],
            None,
        )
        .await;
        assert_eq!(
            unauth.status, 401,
            "Expected 401 for unauthenticated LAN GET {path}"
        );
        assert_eq!(unauth.json()["error"]["code"], "DEVICE_UNAUTHORIZED");
    }

    // Public endpoints (/health, /setup/ca.mobileconfig, /auth/session, PWA /) stay reachable on LAN
    let lan_health = https_request(
        &connector,
        addr,
        "nightly-journal.local",
        "GET",
        "/health",
        &lan_host,
        &[],
        None,
    )
    .await;
    assert_eq!(lan_health.status, 200);

    let lan_session_before = https_request(
        &connector,
        addr,
        "nightly-journal.local",
        "GET",
        "/auth/session",
        &lan_host,
        &[],
        None,
    )
    .await;
    assert_eq!(lan_session_before.status, 200);
    assert_eq!(lan_session_before.json()["authenticated"], false);
    assert_eq!(lan_session_before.json()["revoked"], false);

    // 4. Localhost generates a one-time QR pairing token
    let create_token_resp = https_request(
        &connector,
        addr,
        "localhost",
        "POST",
        "/admin/api/pairing-tokens",
        &local_host,
        &[],
        Some(r#"{"label":"Daniel's iPhone"}"#),
    )
    .await;
    assert_eq!(create_token_resp.status, 200);
    let token_json = create_token_resp.json();
    let pairing_token = token_json["token"].as_str().unwrap().to_string();
    let pairing_url = token_json["pairing_url"].as_str().unwrap();
    let qr_svg = token_json["qr_svg"].as_str().unwrap();
    assert!(pairing_url.contains(&format!(
        "https://nightly-journal.local:{}/?pair={pairing_token}",
        addr.port()
    )));
    assert!(qr_svg.starts_with("<svg "));

    // 5. LAN client exchanges the pairing token -> receives HttpOnly; Secure; SameSite=Strict cookie + Bearer token
    let pair_body = json!({ "token": pairing_token }).to_string();
    let pair_resp = https_request(
        &connector,
        addr,
        "nightly-journal.local",
        "POST",
        "/auth/pair",
        &lan_host,
        &[],
        Some(&pair_body),
    )
    .await;
    assert_eq!(pair_resp.status, 200);

    let set_cookies = pair_resp.header_values("set-cookie");
    assert_eq!(set_cookies.len(), 1);
    let cookie_header = set_cookies[0];
    assert!(cookie_header.contains("nj_device_session="));
    assert!(cookie_header.contains("HttpOnly"));
    assert!(cookie_header.contains("Secure"));
    assert!(cookie_header.contains("SameSite=Strict"));

    let pair_json = pair_resp.json();
    let device_token = pair_json["token"].as_str().unwrap().to_string();
    let device_id = pair_json["device"]["id"].as_str().unwrap().to_string();
    assert_eq!(pair_json["device"]["label"], "Daniel's iPhone");
    assert!(cookie_header.starts_with(&format!("nj_device_session={device_token};")));

    // Device token must be stored hashed on disk, never in plaintext
    let persisted_devices =
        fs::read_to_string(journals_dir.join(".auth").join("devices.json")).unwrap();
    assert!(!persisted_devices.contains(&device_token));
    assert!(persisted_devices.contains(&hash_token(&device_token)));

    // 6. Reusing the same one-time pairing token immediately fails
    let reuse_resp = https_request(
        &connector,
        addr,
        "nightly-journal.local",
        "POST",
        "/auth/pair",
        &lan_host,
        &[],
        Some(&pair_body),
    )
    .await;
    assert_eq!(reuse_resp.status, 401);
    assert_eq!(reuse_resp.json()["error"]["code"], "INVALID_PAIRING_TOKEN");

    // 7. Advance clock and verify BOTH session cookie and Authorization: Bearer work on LAN
    *now_lock.write().unwrap() += Duration::seconds(30);
    let cookie_kv = format!("nj_device_session={device_token}");
    let bearer_val = format!("Bearer {device_token}");

    let cookie_entries = https_request(
        &connector,
        addr,
        "nightly-journal.local",
        "GET",
        "/entries",
        &lan_host,
        &[("Cookie", &cookie_kv)],
        None,
    )
    .await;
    assert_eq!(cookie_entries.status, 200);

    let cookie_session = https_request(
        &connector,
        addr,
        "nightly-journal.local",
        "GET",
        "/auth/session",
        &lan_host,
        &[("Cookie", &cookie_kv)],
        None,
    )
    .await;
    assert_eq!(cookie_session.status, 200);
    assert_eq!(cookie_session.json()["authenticated"], true);
    assert_eq!(cookie_session.json()["via"], "cookie");

    let bearer_prompts = https_request(
        &connector,
        addr,
        "nightly-journal.local",
        "GET",
        "/prompts",
        &lan_host,
        &[("Authorization", &bearer_val)],
        None,
    )
    .await;
    assert_eq!(bearer_prompts.status, 200);

    let bearer_session = https_request(
        &connector,
        addr,
        "nightly-journal.local",
        "GET",
        "/auth/session",
        &lan_host,
        &[("Authorization", &bearer_val)],
        None,
    )
    .await;
    assert_eq!(bearer_session.status, 200);
    assert_eq!(bearer_session.json()["authenticated"], true);
    assert_eq!(bearer_session.json()["via"], "bearer");

    // 8. Localhost admin devices list shows metadata with updated last_seen_at
    let devices_resp = https_request(
        &connector,
        addr,
        "localhost",
        "GET",
        "/admin/api/devices",
        &local_host,
        &[],
        None,
    )
    .await;
    assert_eq!(devices_resp.status, 200);
    let devices_json = devices_resp.json();
    let devices = devices_json["devices"].as_array().unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0]["id"], device_id);
    assert_eq!(devices[0]["label"], "Daniel's iPhone");
    let paired_at: DateTime<Utc> = devices[0]["paired_at"].as_str().unwrap().parse().unwrap();
    let last_seen_at: DateTime<Utc> = devices[0]["last_seen_at"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(last_seen_at > paired_at);

    // LAN client cannot revoke even with a valid device session
    let lan_revoke = https_request(
        &connector,
        addr,
        "nightly-journal.local",
        "POST",
        &format!("/admin/api/devices/{device_id}/revoke"),
        &lan_host,
        &[("Cookie", &cookie_kv)],
        None,
    )
    .await;
    assert_eq!(lan_revoke.status, 403);

    // 9. Localhost revokes the device -> immediately invalidates BOTH cookie and Bearer token
    let revoke_resp = https_request(
        &connector,
        addr,
        "localhost",
        "POST",
        &format!("/admin/api/devices/{device_id}/revoke"),
        &local_host,
        &[],
        None,
    )
    .await;
    assert_eq!(revoke_resp.status, 200);
    assert_eq!(revoke_resp.json()["revoked"], true);

    let revoked_cookie = https_request(
        &connector,
        addr,
        "nightly-journal.local",
        "GET",
        "/entries",
        &lan_host,
        &[("Cookie", &cookie_kv)],
        None,
    )
    .await;
    assert_eq!(revoked_cookie.status, 401);
    assert_eq!(
        revoked_cookie.json()["error"]["code"],
        "DEVICE_UNAUTHORIZED"
    );

    let revoked_bearer = https_request(
        &connector,
        addr,
        "nightly-journal.local",
        "GET",
        "/entries",
        &lan_host,
        &[("Authorization", &bearer_val)],
        None,
    )
    .await;
    assert_eq!(revoked_bearer.status, 401);
    assert_eq!(
        revoked_bearer.json()["error"]["code"],
        "DEVICE_UNAUTHORIZED"
    );

    let revoked_session = https_request(
        &connector,
        addr,
        "nightly-journal.local",
        "GET",
        "/auth/session",
        &lan_host,
        &[("Cookie", &cookie_kv)],
        None,
    )
    .await;
    assert_eq!(revoked_session.status, 200);
    assert_eq!(revoked_session.json()["authenticated"], false);
    assert_eq!(revoked_session.json()["revoked"], true);

    let devices_after = https_request(
        &connector,
        addr,
        "localhost",
        "GET",
        "/admin/api/devices",
        &local_host,
        &[],
        None,
    )
    .await;
    assert_eq!(devices_after.status, 200);
    assert!(
        devices_after.json()["devices"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    let _ = shutdown_tx.send(());
    server_task.await.unwrap().unwrap();
    supervisor.shutdown().await;
}

#[tokio::test]
async fn https_pairing_token_expires_after_ttl() {
    let dir = TempDir::new().unwrap();
    let journals_dir = dir.path().join("journals");
    let cert_dir = dir.path().join("certs");

    let now_lock = Arc::new(RwLock::new(Utc::now()));
    let clock_ref = Arc::clone(&now_lock);
    let clock: Clock = Arc::new(move || *clock_ref.read().unwrap());

    let tls = Arc::new(TlsMaterial::load_or_generate(&cert_dir, "nightly-journal.local").unwrap());
    let server_config = tls.server_config().unwrap();

    let settings = Settings {
        journals_dir,
        tls_cert_dir: cert_dir,
        pairing_token_ttl_secs: 60,
        ..Settings::default()
    };
    let (app, supervisor) =
        build_app_with_supervisor_clock_and_tls(settings, clock, Some(Arc::clone(&tls))).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();

    let server_task = tokio::spawn(async move {
        serve_https(listener, app, server_config, async {
            let _ = shutdown_rx.await;
        })
        .await
    });

    let connector = build_tls_connector(&tls);
    let local_host = format!("localhost:{}", addr.port());
    let lan_host = format!("nightly-journal.local:{}", addr.port());

    let create_resp = https_request(
        &connector,
        addr,
        "localhost",
        "POST",
        "/admin/api/pairing-tokens",
        &local_host,
        &[],
        Some("{}"),
    )
    .await;
    assert_eq!(create_resp.status, 200);
    let token = create_resp.json()["token"].as_str().unwrap().to_string();

    // Advance past 60s TTL
    *now_lock.write().unwrap() += Duration::seconds(61);

    let pair_resp = https_request(
        &connector,
        addr,
        "nightly-journal.local",
        "POST",
        "/auth/pair",
        &lan_host,
        &[],
        Some(&json!({ "token": token }).to_string()),
    )
    .await;
    assert_eq!(pair_resp.status, 401);
    assert_eq!(pair_resp.json()["error"]["code"], "INVALID_PAIRING_TOKEN");

    let _ = shutdown_tx.send(());
    server_task.await.unwrap().unwrap();
    supervisor.shutdown().await;
}

#[tokio::test]
async fn remote_lan_ip_spoofing_localhost_host_header_is_rejected() {
    let dir = TempDir::new().unwrap();
    let settings = Settings {
        journals_dir: dir.path().join("journals"),
        tls_cert_dir: dir.path().join("certs"),
        ..Settings::default()
    };
    let app = build_app(settings).unwrap();

    let lan_peer = ConnectInfo(SocketAddr::from(([192, 168, 1, 77], 54321)));

    let admin_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/admin")
                .header(header::HOST, "localhost:8000")
                .extension(lan_peer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(admin_resp.status(), StatusCode::FORBIDDEN);

    let entries_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/entries")
                .header(header::HOST, "localhost:8000")
                .extension(lan_peer)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(entries_resp.status(), StatusCode::UNAUTHORIZED);

    // Cross-origin LAN Origin targeting localhost /admin must be rejected and receive no CORS header
    let cross_origin_admin = app
        .clone()
        .oneshot(
            Request::builder()
                .method(Method::POST)
                .uri("/admin/api/pairing-tokens")
                .header(header::HOST, "localhost:8000")
                .header(header::ORIGIN, "https://nightly-journal.local:8000")
                .extension(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 54321))))
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(cross_origin_admin.status(), StatusCode::FORBIDDEN);
    assert!(
        cross_origin_admin
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .is_none()
    );

    // Dual-stack IPv4-mapped IPv6 loopback (::ffff:127.0.0.1) is recognized as localhost
    let mapped_v6_loopback = ConnectInfo(SocketAddr::from((
        std::net::Ipv4Addr::LOCALHOST.to_ipv6_mapped(),
        54321,
    )));
    let mapped_admin = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/admin/api/devices")
                .header(header::HOST, "localhost:8000")
                .extension(mapped_v6_loopback)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(mapped_admin.status(), StatusCode::OK);
}
