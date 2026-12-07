use std::fs;
use std::net::TcpListener;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use nightly_journal_server::config::Settings;
use nightly_journal_server::sidecar::{SidecarKind, SidecarSupervisor};
use tempfile::TempDir;

fn free_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn stub_script_path() -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("stub_sidecar.mjs")
        .to_string_lossy()
        .to_string()
}

async fn wait_until<F, Fut>(timeout: Duration, mut pred: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    panic!("Condition not met within {:?}", timeout);
}

#[tokio::test]
async fn supervisor_starts_health_polls_restarts_on_crash_and_stops_cleanly() {
    let tmp = TempDir::new().unwrap();
    let whisper_port = free_port();
    let llama_port = free_port();
    let whisper_state = tmp.path().join("whisper_pids.txt");
    let llama_state = tmp.path().join("llama_pids.txt");

    let script = stub_script_path();

    let mut settings = Settings::default();
    settings.journals_dir = tmp.path().to_path_buf();
    settings.whisper_server_url = format!("http://127.0.0.1:{whisper_port}");
    settings.whisper_server_bin = Some(PathBuf::from("node"));
    settings.whisper_server_args = vec![
        script.clone(),
        whisper_port.to_string(),
        whisper_state.to_string_lossy().to_string(),
    ];
    settings.llama_server_url = format!("http://127.0.0.1:{llama_port}");
    settings.llama_server_bin = Some(PathBuf::from("node"));
    settings.llama_server_args = vec![
        script,
        llama_port.to_string(),
        llama_state.to_string_lossy().to_string(),
    ];
    settings.sidecar_health_interval_ms = 80;
    settings.sidecar_health_timeout_ms = 500;
    settings.sidecar_restart_initial_backoff_ms = 100;
    settings.sidecar_restart_max_backoff_ms = 400;
    settings.sidecar_max_restarts = 3;

    let supervisor = SidecarSupervisor::from_settings(&settings);

    // 1. Both sidecars start and become healthy via health-polling.
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if supervisor.status(SidecarKind::Whisper).ready
            && supervisor.status(SidecarKind::Llama).ready
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    assert!(
        supervisor.status(SidecarKind::Whisper).ready
            && supervisor.status(SidecarKind::Llama).ready,
        "Sidecars did not become ready: whisper={:?}, llama={:?}",
        supervisor.status(SidecarKind::Whisper),
        supervisor.status(SidecarKind::Llama),
    );

    let initial_llama_pids = fs::read_to_string(&llama_state).unwrap();
    assert_eq!(initial_llama_pids.lines().count(), 1);
    assert_eq!(supervisor.status(SidecarKind::Llama).restart_count, 0);

    // 2. Crash llama-server; whisper-server stays healthy while llama restarts with backoff.
    let client = reqwest::Client::new();
    let crash_resp = client
        .post(format!("http://127.0.0.1:{llama_port}/crash"))
        .send()
        .await
        .unwrap();
    assert!(crash_resp.status().is_success());

    wait_until(Duration::from_secs(5), || async {
        let status = supervisor.status(SidecarKind::Llama);
        status.restart_count >= 1 && status.ready
    })
    .await;

    let after_crash_pids = fs::read_to_string(&llama_state).unwrap();
    assert!(
        after_crash_pids.lines().count() >= 2,
        "expected llama-server to respawn with a new PID, got: {after_crash_pids}"
    );
    assert_eq!(supervisor.status(SidecarKind::Whisper).restart_count, 0);
    assert!(supervisor.status(SidecarKind::Whisper).ready);

    // 3. Shutdown cleanly stops both child processes and endpoints become unreachable.
    supervisor.shutdown().await;

    assert!(!supervisor.status(SidecarKind::Whisper).running);
    assert!(!supervisor.status(SidecarKind::Llama).running);
    assert!(
        client
            .get(format!("http://127.0.0.1:{whisper_port}/health"))
            .timeout(Duration::from_millis(300))
            .send()
            .await
            .is_err(),
        "whisper-server should be stopped after shutdown"
    );
    assert!(
        client
            .get(format!("http://127.0.0.1:{llama_port}/health"))
            .timeout(Duration::from_millis(300))
            .send()
            .await
            .is_err(),
        "llama-server should be stopped after shutdown"
    );
}
