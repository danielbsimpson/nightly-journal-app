use std::io;
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Utc;
use nightly_journal_server::config::Settings;
use nightly_journal_server::models::{Entry, Mood};
use nightly_journal_server::router::build_app_with_state_and_tls;
use nightly_journal_server::sidecar::SidecarKind;
use nightly_journal_server::sleep::{
    OsSleepObserver, SleepCallback, SleepObserver, SleepSubscription, wire_sleep_lock,
};
use nightly_journal_server::tray::{
    BrowserOpener, JournalLockState, SidecarReadinessState, TrayAction, TrayActionOutcome,
    TrayController, TrayStatusSnapshot, build_tray_icon, project_tray_menu,
};
use nightly_journal_server::vault::VaultError;
use tempfile::TempDir;
use tokio::sync::watch;
use uuid::Uuid;

struct FakeSleepObserver {
    callbacks: Arc<Mutex<Vec<SleepCallback>>>,
    unregistered: Arc<Mutex<usize>>,
}

impl FakeSleepObserver {
    fn new() -> Self {
        Self {
            callbacks: Arc::new(Mutex::new(Vec::new())),
            unregistered: Arc::new(Mutex::new(0)),
        }
    }

    fn emit_sleep(&self) {
        let cbs = self.callbacks.lock().unwrap().clone();
        for cb in cbs {
            cb();
        }
    }

    fn unregistered_count(&self) -> usize {
        *self.unregistered.lock().unwrap()
    }
}

impl SleepObserver for FakeSleepObserver {
    fn subscribe(&self, on_sleep: SleepCallback) -> io::Result<SleepSubscription> {
        self.callbacks.lock().unwrap().push(on_sleep);
        let unregistered = Arc::clone(&self.unregistered);
        let callbacks = Arc::clone(&self.callbacks);
        Ok(SleepSubscription::from_cleanup(move || {
            callbacks.lock().unwrap().clear();
            *unregistered.lock().unwrap() += 1;
        }))
    }
}

fn sample_settings(dir: &TempDir) -> Settings {
    Settings {
        journals_dir: dir.path().to_path_buf(),
        tls_enabled: false,
        mdns_enabled: false,
        tray_enabled: false,
        ..Settings::default()
    }
}

fn sample_entry() -> Entry {
    Entry {
        id: Uuid::new_v4(),
        created_at: Utc::now(),
        edited_at: None,
        title: "Evening walk".to_string(),
        summary: "Walked by the river before dusk.".to_string(),
        mood: Mood::Reflective,
        tags: vec!["walk".to_string()],
        action_items: vec![],
        raw_transcript: "Walked by the river before dusk.".to_string(),
        audio_duration_seconds: 12.0,
        prompt: None,
    }
}

#[tokio::test]
async fn sleep_event_immediately_locks_unlocked_encrypted_journal_and_wipes_index() {
    let tmp = TempDir::new().unwrap();
    let settings = sample_settings(&tmp);
    let (_router, state) = build_app_with_state_and_tls(settings, None).unwrap();

    let entry = sample_entry();
    state.index.write().unwrap().upsert(&entry);
    state
        .vault
        .enable_and_migrate("correct-horse-battery-staple", None, Utc::now())
        .unwrap();

    assert!(state.vault.active_key(Utc::now()).unwrap().is_some());
    assert_eq!(state.index.read().unwrap().len(), 1);

    let observer = FakeSleepObserver::new();
    let subscription = wire_sleep_lock(&observer, Arc::clone(&state)).unwrap();

    observer.emit_sleep();

    assert!(matches!(
        state.vault.active_key(Utc::now()),
        Err(VaultError::Locked)
    ));
    assert_eq!(state.index.read().unwrap().len(), 0);

    drop(subscription);
    assert_eq!(observer.unregistered_count(), 1);
    state.supervisor.shutdown().await;
}

#[test]
fn os_sleep_observer_subscribes_and_unregisters_cleanly() {
    let observer = OsSleepObserver::new();
    let sub = observer.subscribe(Arc::new(|| {})).unwrap();
    drop(sub);
}

struct FakeBrowserOpener {
    opened_urls: Arc<Mutex<Vec<String>>>,
}

impl FakeBrowserOpener {
    fn new() -> Self {
        Self {
            opened_urls: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn urls(&self) -> Vec<String> {
        self.opened_urls.lock().unwrap().clone()
    }
}

impl BrowserOpener for FakeBrowserOpener {
    fn open_url(&self, url: &str) -> io::Result<()> {
        self.opened_urls.lock().unwrap().push(url.to_string());
        Ok(())
    }
}

#[test]
fn project_tray_menu_reflects_server_sidecars_vault_and_paired_devices() {
    let unlocked = TrayStatusSnapshot {
        server_running: true,
        bound_port: 8443,
        tls_enabled: true,
        whisper: SidecarReadinessState::Ready,
        llama: SidecarReadinessState::Starting,
        lock_state: JournalLockState::Unlocked,
        paired_device_count: 2,
    };
    let model = project_tray_menu(&unlocked);
    assert_eq!(
        model.server_label,
        "Server: Running (https://127.0.0.1:8443)"
    );
    assert_eq!(model.whisper_label, "Whisper (STT): Ready");
    assert_eq!(model.llama_label, "Llama (LLM): Starting…");
    assert_eq!(model.vault_label, "Journal: Unlocked");
    assert_eq!(model.devices_label, "Paired Devices: 2");
    assert!(model.can_lock_now);
    assert!(model.tooltip.contains("Nightly Journal"));

    let locked = TrayStatusSnapshot {
        server_running: true,
        bound_port: 8000,
        tls_enabled: false,
        whisper: SidecarReadinessState::Unavailable,
        llama: SidecarReadinessState::Ready,
        lock_state: JournalLockState::Locked,
        paired_device_count: 0,
    };
    let locked_model = project_tray_menu(&locked);
    assert_eq!(
        locked_model.server_label,
        "Server: Running (http://127.0.0.1:8000)"
    );
    assert_eq!(locked_model.whisper_label, "Whisper (STT): Unavailable");
    assert_eq!(locked_model.llama_label, "Llama (LLM): Ready");
    assert_eq!(locked_model.vault_label, "Journal: Locked");
    assert_eq!(locked_model.devices_label, "Paired Devices: 0");
    assert!(!locked_model.can_lock_now);

    let unencrypted = TrayStatusSnapshot {
        lock_state: JournalLockState::Unencrypted,
        ..locked
    };
    let unencrypted_model = project_tray_menu(&unencrypted);
    assert_eq!(unencrypted_model.vault_label, "Journal: Unencrypted");
    assert!(!unencrypted_model.can_lock_now);
}

#[tokio::test]
async fn tray_controller_actions_open_urls_lock_journal_and_trigger_clean_shutdown() {
    let tmp = TempDir::new().unwrap();
    let settings = sample_settings(&tmp);
    let (_router, state) = build_app_with_state_and_tls(settings, None).unwrap();

    // Seed an entry, enable encryption (starts unlocked), and pair one device.
    let entry = sample_entry();
    state.index.write().unwrap().upsert(&entry);
    state
        .vault
        .enable_and_migrate("correct-horse-battery-staple", None, Utc::now())
        .unwrap();

    let now = Utc::now();
    let token = state
        .auth
        .create_pairing_token(now, Some("Test iPhone"), 300);
    state
        .auth
        .exchange_pairing_token(&token.raw_token, Some("Test iPhone"), now)
        .unwrap();

    let browser = Arc::new(FakeBrowserOpener::new());
    let server_running = Arc::new(AtomicBool::new(true));
    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let controller = TrayController::new(
        Arc::clone(&state),
        8123,
        Arc::clone(&server_running),
        browser.clone(),
        shutdown_tx,
    );

    let initial = controller.menu_model();
    assert_eq!(
        initial.server_label,
        "Server: Running (http://127.0.0.1:8123)"
    );
    assert_eq!(initial.vault_label, "Journal: Unlocked");
    assert_eq!(initial.devices_label, "Paired Devices: 1");
    assert!(initial.can_lock_now);

    assert_eq!(
        controller.handle_action(TrayAction::OpenAdminUi),
        TrayActionOutcome::OpenedUrl("http://127.0.0.1:8123/admin".to_string())
    );
    assert_eq!(
        controller.handle_action(TrayAction::OpenQrPairing),
        TrayActionOutcome::OpenedUrl("http://127.0.0.1:8123/admin#pairing".to_string())
    );
    assert_eq!(
        browser.urls(),
        vec![
            "http://127.0.0.1:8123/admin".to_string(),
            "http://127.0.0.1:8123/admin#pairing".to_string(),
        ]
    );

    assert_eq!(
        controller.handle_action(TrayAction::LockJournal),
        TrayActionOutcome::LockedJournal(true)
    );
    assert!(matches!(
        state.vault.active_key(Utc::now()),
        Err(VaultError::Locked)
    ));
    assert_eq!(state.index.read().unwrap().len(), 0);

    let after_lock = controller.menu_model();
    assert_eq!(after_lock.vault_label, "Journal: Locked");
    assert!(!after_lock.can_lock_now);

    assert_eq!(
        controller.handle_action(TrayAction::Quit),
        TrayActionOutcome::ShutdownRequested
    );
    assert!(*shutdown_rx.borrow_and_update());

    server_running.store(false, Ordering::Release);
    assert_eq!(controller.menu_model().server_label, "Server: Stopped");

    state.supervisor.shutdown().await;
}

#[test]
fn tray_icon_builds_valid_native_icon() {
    let icon = build_tray_icon();
    assert!(icon.is_ok(), "Expected valid RGBA tray icon: {icon:?}");
}

#[tokio::test]
async fn tray_tracks_independent_sidecar_readiness_and_quit_shuts_down_managed_sidecars() {
    let tmp = TempDir::new().unwrap();
    let whisper_port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let unused_llama_port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let whisper_pids = tmp.path().join("whisper_pids.txt");
    let stub_script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("stub_sidecar.mjs")
        .to_string_lossy()
        .to_string();

    let mut settings = sample_settings(&tmp);
    settings.whisper_server_url = format!("http://127.0.0.1:{whisper_port}");
    settings.whisper_server_bin = Some(PathBuf::from("node"));
    settings.whisper_server_args = vec![
        stub_script,
        whisper_port.to_string(),
        whisper_pids.to_string_lossy().to_string(),
    ];
    settings.llama_server_url = format!("http://127.0.0.1:{unused_llama_port}");
    settings.llama_server_bin = None;
    settings.sidecar_health_interval_ms = 50;
    settings.sidecar_health_timeout_ms = 200;

    let (_router, state) = build_app_with_state_and_tls(settings, None).unwrap();
    let browser = Arc::new(FakeBrowserOpener::new());
    let server_running = Arc::new(AtomicBool::new(true));
    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let controller = TrayController::new(
        Arc::clone(&state),
        8000,
        server_running,
        browser,
        shutdown_tx,
    );

    // Wait for managed whisper-server to become ready while llama-server stays unavailable.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        controller.probe_sidecars().await;
        if state.supervisor.status(SidecarKind::Whisper).ready {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "whisper-server stub did not become ready in time"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let model = controller.menu_model();
    assert_eq!(model.whisper_label, "Whisper (STT): Ready");
    assert_eq!(model.llama_label, "Llama (LLM): Unavailable");

    assert_eq!(
        controller.handle_action(TrayAction::Quit),
        TrayActionOutcome::ShutdownRequested
    );
    assert!(*shutdown_rx.borrow_and_update());

    state.supervisor.shutdown().await;
    let whisper_after = state.supervisor.status(SidecarKind::Whisper);
    assert!(!whisper_after.running);
    assert!(!whisper_after.ready);
}
