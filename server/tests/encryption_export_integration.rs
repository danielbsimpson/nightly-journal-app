use std::fs;
use std::io::{Cursor, Read};
use std::net::SocketAddr;
use std::sync::{Arc, RwLock};

use chrono::{Duration, Utc};
use nightly_journal_server::config::Settings;
use nightly_journal_server::router::{Clock, build_app_with_supervisor_clock_and_tls};
use nightly_journal_server::tls::{TlsMaterial, serve_https};
use nightly_journal_server::vault::ENCRYPTION_CONFIG_FILENAME;
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio_rustls::TlsConnector;

struct RawHttpResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl RawHttpResponse {
    fn header_values(&self, name: &str) -> Vec<&str> {
        self.headers
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
            .collect()
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|err| panic!("Invalid JSON body ({err}):\n{}", self.text()))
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

    let sep = buf
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or_else(|| panic!("Malformed HTTP response"));
    let head_str = String::from_utf8(buf[..sep].to_vec()).unwrap();
    let body_raw = &buf[sep + 4..];

    let mut lines = head_str.split("\r\n");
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
        decode_chunked_bytes(body_raw)
    } else {
        body_raw.to_vec()
    };

    RawHttpResponse {
        status,
        headers,
        body,
    }
}

fn decode_chunked_bytes(mut raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(pos) = raw.windows(2).position(|w| w == b"\r\n") {
        let size_str = std::str::from_utf8(&raw[..pos]).unwrap_or("0").trim();
        let size = usize::from_str_radix(size_str, 16).unwrap_or(0);
        if size == 0 {
            break;
        }
        let chunk_start = pos + 2;
        let chunk_end = chunk_start + size;
        out.extend_from_slice(&raw[chunk_start..chunk_end]);
        raw = &raw[chunk_end + 2..];
    }
    out
}

async fn start_https_server(
    settings: Settings,
    clock: Clock,
    tls: Arc<TlsMaterial>,
) -> (SocketAddr, oneshot::Sender<()>, tokio::task::JoinHandle<()>) {
    let (app, _supervisor) =
        build_app_with_supervisor_clock_and_tls(settings, clock, Some(Arc::clone(&tls))).unwrap();
    let server_config = tls.server_config().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
    let handle = tokio::spawn(async move {
        serve_https(listener, app, server_config, async move {
            let _ = shutdown_rx.await;
        })
        .await
        .unwrap();
    });
    (addr, shutdown_tx, handle)
}

#[tokio::test]
async fn https_opt_in_encryption_migration_locked_423_phone_unlock_idle_lock_and_plaintext_export()
{
    let dir = TempDir::new().unwrap();
    let journals_dir = dir.path().join("journals");
    let cert_dir = dir.path().join("certs");

    let t0 = Utc::now();
    let now_lock = Arc::new(RwLock::new(t0));
    let clock_ref = Arc::clone(&now_lock);
    let clock: Clock = Arc::new(move || *clock_ref.read().unwrap());

    let tls = Arc::new(TlsMaterial::load_or_generate(&cert_dir, "nightly-journal.local").unwrap());
    let connector = build_tls_connector(&tls);

    let settings = Settings {
        journals_dir: journals_dir.clone(),
        tls_cert_dir: cert_dir.clone(),
        tls_enabled: true,
        mdns_enabled: false,
        idle_lock_secs: 120,
        ..Settings::default()
    };

    // -----------------------------------------------------------------------
    // Phase 1: Plaintext mode works unchanged & supports localhost plaintext export
    // -----------------------------------------------------------------------
    let (addr1, shutdown1, handle1) =
        start_https_server(settings.clone(), Arc::clone(&clock), Arc::clone(&tls)).await;
    let local_host = format!("localhost:{}", addr1.port());
    let lan_host = format!("nightly-journal.local:{}", addr1.port());

    // Create a plaintext Entry from localhost
    let create_body = json!({
        "title": "Secret Midnight Reflection",
        "summary": "Quiet thoughts about the year ahead.",
        "mood": "reflective",
        "tags": ["night", "clarity", "peace"],
        "action_items": ["Write thank-you card"],
        "raw_transcript": "This is my private verbatim transcript.",
        "audio_duration_seconds": 19.5
    })
    .to_string();

    let created_resp = https_request(
        &connector,
        addr1,
        "localhost",
        "POST",
        "/entries",
        &local_host,
        &[],
        Some(&create_body),
    )
    .await;
    assert_eq!(created_resp.status, 201);
    let entry_id = created_resp.json()["id"].as_str().unwrap().to_string();
    let short_id = &entry_id[..8];

    // Verify ADR-0001 plaintext slugged JSON file exists
    let plain_files: Vec<String> = fs::read_dir(&journals_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".json"))
        .collect();
    assert_eq!(plain_files.len(), 1);
    assert!(plain_files[0].contains("secret-midnight-reflection"));

    // Plaintext export works from localhost in JSON, Markdown, ZIP, and single-Entry MD/Text/PDF
    let exp_json = https_request(
        &connector,
        addr1,
        "localhost",
        "GET",
        "/export?format=json",
        &local_host,
        &[],
        None,
    )
    .await;
    assert_eq!(exp_json.status, 200);
    assert_eq!(exp_json.json()["entry_count"], 1);

    let exp_md = https_request(
        &connector,
        addr1,
        "localhost",
        "GET",
        "/export?format=markdown",
        &local_host,
        &[],
        None,
    )
    .await;
    assert_eq!(exp_md.status, 200);
    assert!(exp_md.text().contains("# Secret Midnight Reflection"));

    let exp_zip = https_request(
        &connector,
        addr1,
        "localhost",
        "GET",
        "/export?format=zip",
        &local_host,
        &[],
        None,
    )
    .await;
    assert_eq!(exp_zip.status, 200);
    let zip_archive = zip::ZipArchive::new(Cursor::new(exp_zip.body.clone())).unwrap();
    assert_eq!(zip_archive.len(), 1);

    // Single-Entry plaintext export (Markdown, Text, PDF) in plaintext mode
    for (fmt, marker) in [
        ("markdown", "# Secret Midnight Reflection"),
        ("text", "This is my private verbatim transcript."),
        ("pdf", "%PDF-1.4\n"),
    ] {
        let single_plain = https_request(
            &connector,
            addr1,
            "localhost",
            "GET",
            &format!("/entries/{entry_id}/export?format={fmt}"),
            &local_host,
            &[],
            None,
        )
        .await;
        assert_eq!(single_plain.status, 200);
        assert!(single_plain.text().contains(marker));
    }

    // Calling /vault/lock in plaintext mode must NOT wipe the plaintext EntryIndex
    let noop_lock = https_request(
        &connector,
        addr1,
        "localhost",
        "POST",
        "/vault/lock",
        &local_host,
        &[],
        None,
    )
    .await;
    assert_eq!(noop_lock.status, 200);
    let plain_admin_status = https_request(
        &connector,
        addr1,
        "localhost",
        "GET",
        "/admin/api/status",
        &local_host,
        &[],
        None,
    )
    .await;
    assert_eq!(plain_admin_status.status, 200);
    assert_eq!(plain_admin_status.json()["indexed_entries"], 1);

    // Pair an iPhone over TLS so we can test remote unlock/lock AND verify export is localhost-only
    let qr_resp = https_request(
        &connector,
        addr1,
        "localhost",
        "POST",
        "/admin/api/pairing-tokens",
        &local_host,
        &[],
        Some(r#"{"label":"Daniel's iPhone"}"#),
    )
    .await;
    assert_eq!(qr_resp.status, 200);
    let pair_token = qr_resp.json()["token"].as_str().unwrap().to_string();

    let pair_resp = https_request(
        &connector,
        addr1,
        "nightly-journal.local",
        "POST",
        "/auth/pair",
        &lan_host,
        &[],
        Some(&json!({ "token": pair_token }).to_string()),
    )
    .await;
    assert_eq!(pair_resp.status, 200);
    let device_token = pair_resp.json()["token"].as_str().unwrap().to_string();
    let bearer_header = format!("Bearer {device_token}");

    // Export from non-localhost (paired phone) must be rejected with 403 LOCALHOST_ONLY
    let remote_export = https_request(
        &connector,
        addr1,
        "nightly-journal.local",
        "GET",
        "/export?format=json",
        &lan_host,
        &[("Authorization", &bearer_header)],
        None,
    )
    .await;
    assert_eq!(remote_export.status, 403);
    assert_eq!(remote_export.json()["error"]["code"], "LOCALHOST_ONLY");

    // -----------------------------------------------------------------------
    // Phase 2: Opt-in passphrase encryption & atomic migration from localhost
    // -----------------------------------------------------------------------
    let passphrase = "violet-night-sky-passphrase";
    let enable_resp = https_request(
        &connector,
        addr1,
        "localhost",
        "POST",
        "/admin/api/encryption/enable",
        &local_host,
        &[],
        Some(&json!({ "passphrase": passphrase, "idle_lock_secs": 90 }).to_string()),
    )
    .await;
    assert_eq!(enable_resp.status, 200);
    let enable_json = enable_resp.json();
    assert_eq!(enable_json["migrated_entries"], 1);
    assert_eq!(enable_json["status"]["enabled"], true);
    assert_eq!(enable_json["status"]["locked"], false);

    // Verify no leftover plaintext Entry .json files, only slug-free YYYY-MM-DD_<short-id>.enc
    let remaining_entry_json: Vec<String> = fs::read_dir(&journals_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".json") && name != ENCRYPTION_CONFIG_FILENAME)
        .collect();
    assert!(remaining_entry_json.is_empty());

    let enc_files: Vec<String> = fs::read_dir(&journals_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".enc"))
        .collect();
    assert_eq!(enc_files.len(), 1);
    assert!(enc_files[0].ends_with(&format!("_{short_id}.enc")));
    assert!(!enc_files[0].to_lowercase().contains("secret"));
    assert!(!enc_files[0].to_lowercase().contains("midnight"));

    // Verify ciphertext and .encryption.json contain no plaintext or passphrase
    let raw_enc = fs::read(journals_dir.join(&enc_files[0])).unwrap();
    let enc_lossy = String::from_utf8_lossy(&raw_enc);
    assert!(!enc_lossy.contains("Secret Midnight Reflection"));
    assert!(!enc_lossy.contains("private verbatim transcript"));
    let enc_cfg = fs::read_to_string(journals_dir.join(ENCRYPTION_CONFIG_FILENAME)).unwrap();
    assert!(!enc_cfg.contains(passphrase));

    // Shut down server #1 to simulate a full restart
    let _ = shutdown1.send(());
    handle1.await.unwrap();

    // -----------------------------------------------------------------------
    // Phase 3: Fresh restart with encryption enabled -> starts LOCKED (423)
    // -----------------------------------------------------------------------
    let (addr2, shutdown2, handle2) =
        start_https_server(settings.clone(), Arc::clone(&clock), Arc::clone(&tls)).await;
    let local_host2 = format!("localhost:{}", addr2.port());
    let lan_host2 = format!("nightly-journal.local:{}", addr2.port());

    let status_locked = https_request(
        &connector,
        addr2,
        "nightly-journal.local",
        "GET",
        "/vault/status",
        &lan_host2,
        &[("Authorization", &bearer_header)],
        None,
    )
    .await;
    assert_eq!(status_locked.status, 200);
    assert_eq!(status_locked.json()["enabled"], true);
    assert_eq!(status_locked.json()["locked"], true);

    // Verify in-memory search index starts empty (0 indexed entries) when locked
    let locked_admin_status = https_request(
        &connector,
        addr2,
        "localhost",
        "GET",
        "/admin/api/status",
        &local_host2,
        &[],
        None,
    )
    .await;
    assert_eq!(locked_admin_status.status, 200);
    assert_eq!(locked_admin_status.json()["vault"]["locked"], true);
    assert_eq!(locked_admin_status.json()["indexed_entries"], 0);

    // Journal API endpoints & export endpoints must return 423 Locked
    for path in [
        "/entries",
        "/tags",
        "/insights",
        "/prompts",
        "/weekly-reviews",
        "/export?format=json",
    ] {
        let locked_resp = https_request(
            &connector,
            addr2,
            "localhost",
            "GET",
            path,
            &local_host2,
            &[],
            None,
        )
        .await;
        assert_eq!(
            locked_resp.status, 423,
            "Expected 423 Locked for {path}, got {}",
            locked_resp.status
        );
        assert_eq!(locked_resp.json()["error"]["code"], "JOURNAL_LOCKED");
    }

    let locked_single_export = https_request(
        &connector,
        addr2,
        "localhost",
        "GET",
        &format!("/entries/{entry_id}/export?format=pdf"),
        &local_host2,
        &[],
        None,
    )
    .await;
    assert_eq!(locked_single_export.status, 423);

    // Wrong passphrase from paired phone over TLS is rejected cleanly
    let bad_unlock = https_request(
        &connector,
        addr2,
        "nightly-journal.local",
        "POST",
        "/vault/unlock",
        &lan_host2,
        &[("Authorization", &bearer_header)],
        Some(r#"{"passphrase":"not-the-right-passphrase"}"#),
    )
    .await;
    assert_eq!(bad_unlock.status, 403);
    assert_eq!(bad_unlock.json()["error"]["code"], "INVALID_PASSPHRASE");

    // -----------------------------------------------------------------------
    // Phase 4: Unlock from paired iPhone over TLS -> RAM key & index rebuilt
    // -----------------------------------------------------------------------
    let phone_unlock = https_request(
        &connector,
        addr2,
        "nightly-journal.local",
        "POST",
        "/vault/unlock",
        &lan_host2,
        &[("Authorization", &bearer_header)],
        Some(&json!({ "passphrase": passphrase }).to_string()),
    )
    .await;
    assert_eq!(phone_unlock.status, 200);
    assert_eq!(phone_unlock.json()["locked"], false);

    // Full journal access works from paired phone
    let list_after_unlock = https_request(
        &connector,
        addr2,
        "nightly-journal.local",
        "GET",
        "/entries?q=Midnight",
        &lan_host2,
        &[("Authorization", &bearer_header)],
        None,
    )
    .await;
    assert_eq!(list_after_unlock.status, 200);
    let entries_arr = list_after_unlock.json();
    assert_eq!(entries_arr.as_array().unwrap().len(), 1);
    assert_eq!(entries_arr[0]["id"], entry_id);

    // Creating a new Entry while encrypted writes a slug-free .enc file
    let second_body = json!({
        "title": "Second Encrypted Thought",
        "summary": "Created directly while encrypted.",
        "mood": "hopeful",
        "tags": ["encrypted", "fresh", "hope"],
        "action_items": [],
        "raw_transcript": "Second private transcript.",
        "audio_duration_seconds": 10.0
    })
    .to_string();
    let second_resp = https_request(
        &connector,
        addr2,
        "nightly-journal.local",
        "POST",
        "/entries",
        &lan_host2,
        &[("Authorization", &bearer_header)],
        Some(&second_body),
    )
    .await;
    assert_eq!(second_resp.status, 201);
    let second_id = second_resp.json()["id"].as_str().unwrap().to_string();
    let second_short = &second_id[..8];
    let all_enc_after: Vec<String> = fs::read_dir(&journals_dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".enc"))
        .collect();
    assert_eq!(all_enc_after.len(), 2);
    assert!(
        all_enc_after
            .iter()
            .any(|name| name.ends_with(&format!("_{second_short}.enc")) && !name.contains("second"))
    );

    // -----------------------------------------------------------------------
    // Phase 5: Plaintext export from localhost works while unlocked in encrypted mode
    // -----------------------------------------------------------------------
    let enc_exp_json = https_request(
        &connector,
        addr2,
        "localhost",
        "GET",
        "/export?format=json",
        &local_host2,
        &[],
        None,
    )
    .await;
    assert_eq!(enc_exp_json.status, 200);
    assert_eq!(enc_exp_json.json()["entry_count"], 2);

    let enc_exp_zip = https_request(
        &connector,
        addr2,
        "localhost",
        "GET",
        "/export?format=zip",
        &local_host2,
        &[],
        None,
    )
    .await;
    assert_eq!(enc_exp_zip.status, 200);
    let mut enc_zip_archive = zip::ZipArchive::new(Cursor::new(enc_exp_zip.body)).unwrap();
    assert_eq!(enc_zip_archive.len(), 2);
    let mut first_md = String::new();
    enc_zip_archive
        .by_index(0)
        .unwrap()
        .read_to_string(&mut first_md)
        .unwrap();
    assert!(first_md.contains("## Transcript"));

    let single_md = https_request(
        &connector,
        addr2,
        "localhost",
        "GET",
        &format!("/entries/{entry_id}/export?format=markdown"),
        &local_host2,
        &[],
        None,
    )
    .await;
    assert_eq!(single_md.status, 200);
    assert!(single_md.text().contains("Secret Midnight Reflection"));

    let single_txt = https_request(
        &connector,
        addr2,
        "localhost",
        "GET",
        &format!("/entries/{entry_id}/export?format=text"),
        &local_host2,
        &[],
        None,
    )
    .await;
    assert_eq!(single_txt.status, 200);
    assert!(
        single_txt
            .text()
            .contains("This is my private verbatim transcript.")
    );

    let single_pdf = https_request(
        &connector,
        addr2,
        "localhost",
        "GET",
        &format!("/entries/{entry_id}/export?format=pdf"),
        &local_host2,
        &[],
        None,
    )
    .await;
    assert_eq!(single_pdf.status, 200);
    assert!(single_pdf.header_values("content-type")[0].starts_with("application/pdf"));
    assert!(single_pdf.text().starts_with("%PDF-1.4\n"));
    assert!(single_pdf.text().contains("Secret Midnight Reflection"));

    // -----------------------------------------------------------------------
    // Phase 6: Explicit lock from paired phone & idle auto-lock wipe RAM key + index
    // -----------------------------------------------------------------------
    let lock_resp = https_request(
        &connector,
        addr2,
        "nightly-journal.local",
        "POST",
        "/vault/lock",
        &lan_host2,
        &[("Authorization", &bearer_header)],
        None,
    )
    .await;
    assert_eq!(lock_resp.status, 200);
    assert_eq!(lock_resp.json()["locked"], true);

    let after_explicit_lock = https_request(
        &connector,
        addr2,
        "localhost",
        "GET",
        "/entries",
        &local_host2,
        &[],
        None,
    )
    .await;
    assert_eq!(after_explicit_lock.status, 423);

    // Confirm in-memory index was wiped on explicit lock
    let admin_after_explicit_lock = https_request(
        &connector,
        addr2,
        "localhost",
        "GET",
        "/admin/api/status",
        &local_host2,
        &[],
        None,
    )
    .await;
    assert_eq!(admin_after_explicit_lock.json()["indexed_entries"], 0);

    // Unlock from localhost, update idle timeout to 30s, advance clock by 31s -> auto-locked!
    let local_unlock = https_request(
        &connector,
        addr2,
        "localhost",
        "POST",
        "/admin/api/encryption/unlock",
        &local_host2,
        &[],
        Some(&json!({ "passphrase": passphrase }).to_string()),
    )
    .await;
    assert_eq!(local_unlock.status, 200);
    assert_eq!(local_unlock.json()["locked"], false);

    let set_idle = https_request(
        &connector,
        addr2,
        "localhost",
        "PUT",
        "/admin/api/encryption/settings",
        &local_host2,
        &[],
        Some(r#"{"idle_lock_secs": 30}"#),
    )
    .await;
    assert_eq!(set_idle.status, 200);
    assert_eq!(set_idle.json()["idle_lock_secs"], 30);

    // Advance deterministic clock past 30 seconds of inactivity
    *now_lock.write().unwrap() = t0 + Duration::seconds(45);

    let after_idle_lock = https_request(
        &connector,
        addr2,
        "nightly-journal.local",
        "GET",
        "/entries",
        &lan_host2,
        &[("Authorization", &bearer_header)],
        None,
    )
    .await;
    assert_eq!(after_idle_lock.status, 423);
    assert_eq!(after_idle_lock.json()["error"]["code"], "JOURNAL_LOCKED");

    // Confirm in-memory index was wiped on idle auto-lock
    let admin_after_idle_lock = https_request(
        &connector,
        addr2,
        "localhost",
        "GET",
        "/admin/api/status",
        &local_host2,
        &[],
        None,
    )
    .await;
    assert_eq!(admin_after_idle_lock.json()["vault"]["locked"], true);
    assert_eq!(admin_after_idle_lock.json()["indexed_entries"], 0);

    let _ = shutdown2.send(());
    handle2.await.unwrap();
}
