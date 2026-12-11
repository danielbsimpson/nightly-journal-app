//! Cross-platform native system tray application (Windows & macOS via `tray-icon`, ADR-0007).
//!
//! Architecture:
//! - Pure state-to-menu projection (`TrayStatusSnapshot` -> `TrayMenuModel` via [`project_tray_menu`])
//! - Testable action controller ([`TrayController`]) behind a [`BrowserOpener`] seam
//! - Thin native `tray-icon` + `tao` event-loop runner ([`run_tray_event_loop`]) that runs on
//!   the main thread (required on macOS and Windows) while the Tokio HTTP/HTTPS server and
//!   managed AI sidecars run in the background.

use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::sync::watch;
use tracing::{error, info, warn};
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{BadIcon, Icon, TrayIcon, TrayIconBuilder};

use crate::router::AppState;
use crate::sidecar::{SidecarKind, SidecarStatus};

/// Display readiness for an individual AI sidecar (`whisper-server` or `llama-server`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidecarReadinessState {
    Ready,
    Starting,
    Unavailable,
}

impl SidecarReadinessState {
    pub fn from_status(status: &SidecarStatus) -> Self {
        if status.ready {
            Self::Ready
        } else if status.managed && status.running {
            Self::Starting
        } else {
            Self::Unavailable
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "Ready",
            Self::Starting => "Starting…",
            Self::Unavailable => "Unavailable",
        }
    }
}

/// Display lock state for the journal vault.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JournalLockState {
    Unencrypted,
    Locked,
    Unlocked,
}

impl JournalLockState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unencrypted => "Unencrypted",
            Self::Locked => "Locked",
            Self::Unlocked => "Unlocked",
        }
    }
}

/// Snapshot of live server, sidecar, vault, and paired-device state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayStatusSnapshot {
    pub server_running: bool,
    pub bound_port: u16,
    pub tls_enabled: bool,
    pub whisper: SidecarReadinessState,
    pub llama: SidecarReadinessState,
    pub lock_state: JournalLockState,
    pub paired_device_count: usize,
}

/// Platform-independent projection of [`TrayStatusSnapshot`] onto tray menu items and tooltip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayMenuModel {
    pub tooltip: String,
    pub server_label: String,
    pub whisper_label: String,
    pub llama_label: String,
    pub vault_label: String,
    pub devices_label: String,
    pub can_lock_now: bool,
}

fn format_local_base_url(tls_enabled: bool, bound_port: u16) -> String {
    let scheme = if tls_enabled { "https" } else { "http" };
    format!("{scheme}://127.0.0.1:{bound_port}")
}

/// Project live server/sidecar/vault status onto tray menu labels and action enablement.
pub fn project_tray_menu(snapshot: &TrayStatusSnapshot) -> TrayMenuModel {
    let base_url = format_local_base_url(snapshot.tls_enabled, snapshot.bound_port);
    let server_label = if snapshot.server_running {
        format!("Server: Running ({base_url})")
    } else {
        "Server: Stopped".to_string()
    };

    let whisper_label = format!("Whisper (STT): {}", snapshot.whisper.label());
    let llama_label = format!("Llama (LLM): {}", snapshot.llama.label());
    let vault_label = format!("Journal: {}", snapshot.lock_state.label());
    let devices_label = format!("Paired Devices: {}", snapshot.paired_device_count);
    let can_lock_now = snapshot.lock_state == JournalLockState::Unlocked;

    let tooltip = if snapshot.server_running {
        format!(
            "Nightly Journal — {} | Whisper: {} | Llama: {}",
            snapshot.lock_state.label(),
            snapshot.whisper.label(),
            snapshot.llama.label(),
        )
    } else {
        "Nightly Journal — Stopped".to_string()
    };

    TrayMenuModel {
        tooltip,
        server_label,
        whisper_label,
        llama_label,
        vault_label,
        devices_label,
        can_lock_now,
    }
}

/// Quick actions exposed in the system tray menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    OpenAdminUi,
    OpenQrPairing,
    LockJournal,
    Quit,
}

/// Outcome returned by [`TrayController::handle_action`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayActionOutcome {
    OpenedUrl(String),
    OpenUrlFailed(String),
    LockedJournal(bool),
    ShutdownRequested,
}

/// Testable seam for opening localhost URLs in the Author's default browser.
pub trait BrowserOpener: Send + Sync {
    fn open_url(&self, url: &str) -> io::Result<()>;
}

/// Production browser opener backed by the `open` crate (Windows `ShellExecuteW`, macOS `open`).
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemBrowserOpener;

impl BrowserOpener for SystemBrowserOpener {
    fn open_url(&self, url: &str) -> io::Result<()> {
        open::that_detached(url)
    }
}

/// Bridges live [`AppState`] with tray status snapshots and menu actions.
pub struct TrayController {
    state: Arc<AppState>,
    bound_port: u16,
    server_running: Arc<AtomicBool>,
    browser: Arc<dyn BrowserOpener>,
    shutdown_tx: watch::Sender<bool>,
}

impl TrayController {
    pub fn new(
        state: Arc<AppState>,
        bound_port: u16,
        server_running: Arc<AtomicBool>,
        browser: Arc<dyn BrowserOpener>,
        shutdown_tx: watch::Sender<bool>,
    ) -> Self {
        Self {
            state,
            bound_port,
            server_running,
            browser,
            shutdown_tx,
        }
    }

    pub async fn probe_sidecars(&self) {
        let _ = self.state.supervisor.probe_readiness().await;
    }

    pub fn admin_url(&self) -> String {
        format!(
            "{}/admin",
            format_local_base_url(self.state.settings.tls_enabled, self.bound_port)
        )
    }

    pub fn qr_pairing_url(&self) -> String {
        format!("{}#pairing", self.admin_url())
    }

    /// Capture a live snapshot of server, sidecar, vault, and paired-device state.
    pub fn snapshot(&self) -> TrayStatusSnapshot {
        let whisper_status = self.state.supervisor.status(SidecarKind::Whisper);
        let llama_status = self.state.supervisor.status(SidecarKind::Llama);

        let vault_status = self.state.vault_status_checked();
        let lock_state = if !vault_status.enabled {
            JournalLockState::Unencrypted
        } else if vault_status.locked {
            JournalLockState::Locked
        } else {
            JournalLockState::Unlocked
        };

        let paired_device_count = self.state.auth.list_active_devices().len();

        TrayStatusSnapshot {
            server_running: self.server_running.load(Ordering::Acquire),
            bound_port: self.bound_port,
            tls_enabled: self.state.settings.tls_enabled,
            whisper: SidecarReadinessState::from_status(&whisper_status),
            llama: SidecarReadinessState::from_status(&llama_status),
            lock_state,
            paired_device_count,
        }
    }

    /// Project the current live state into a [`TrayMenuModel`].
    pub fn menu_model(&self) -> TrayMenuModel {
        project_tray_menu(&self.snapshot())
    }

    /// Dispatch a tray menu action.
    pub fn handle_action(&self, action: TrayAction) -> TrayActionOutcome {
        match action {
            TrayAction::OpenAdminUi => self.open_url(self.admin_url()),
            TrayAction::OpenQrPairing => self.open_url(self.qr_pairing_url()),
            TrayAction::LockJournal => {
                let locked = self.state.lock_journal();
                if locked {
                    info!("Journal locked from system tray; cleared RAM key and in-memory index.");
                }
                TrayActionOutcome::LockedJournal(locked)
            }
            TrayAction::Quit => {
                info!("Quit requested from system tray; initiating clean shutdown.");
                let _ = self.shutdown_tx.send(true);
                TrayActionOutcome::ShutdownRequested
            }
        }
    }

    fn open_url(&self, url: String) -> TrayActionOutcome {
        match self.browser.open_url(&url) {
            Ok(()) => TrayActionOutcome::OpenedUrl(url),
            Err(err) => {
                warn!("Failed to open browser URL {url}: {err}");
                TrayActionOutcome::OpenUrlFailed(err.to_string())
            }
        }
    }
}

/// Build a 32x32 RGBA native tray icon programmatically (dark-navy badge with a crescent moon)
/// so no external icon file is required at runtime on Windows or macOS.
pub fn build_tray_icon() -> Result<Icon, BadIcon> {
    const SIZE: u32 = 32;
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];

    let center = (SIZE as f32 - 1.0) / 2.0;
    let outer_r = 14.5_f32;
    let moon_r = 8.2_f32;
    let cutout_cx = center + 3.8;
    let cutout_cy = center - 2.2;
    let cutout_r = 7.4_f32;

    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt();

            let idx = ((y * SIZE + x) * 4) as usize;
            if dist <= outer_r {
                let cut_dx = x as f32 - cutout_cx;
                let cut_dy = y as f32 - cutout_cy;
                let cut_dist = (cut_dx * cut_dx + cut_dy * cut_dy).sqrt();

                if dist <= moon_r && cut_dist > cutout_r {
                    // Warm soft-blue/ivory crescent moon
                    rgba[idx] = 235;
                    rgba[idx + 1] = 243;
                    rgba[idx + 2] = 255;
                    rgba[idx + 3] = 255;
                } else {
                    // Deep night-sky navy badge
                    rgba[idx] = 20;
                    rgba[idx + 1] = 31;
                    rgba[idx + 2] = 48;
                    rgba[idx + 3] = 255;
                }
            }
        }
    }

    Icon::from_rgba(rgba, SIZE, SIZE)
}

#[derive(Debug)]
enum TrayUserEvent {
    Refresh(TrayMenuModel),
    MenuClick(MenuId),
    Exit,
}

/// Run the native system tray event loop on the current (main) thread until shutdown.
///
/// On macOS, configures `ActivationPolicy::Accessory` so the app lives strictly in the
/// menu bar with no Dock icon. On Windows, pumps the native Win32 message loop for the
/// notification area icon and context menu.
pub fn run_tray_event_loop(
    controller: Arc<TrayController>,
    mut shutdown_rx: watch::Receiver<bool>,
    runtime_handle: tokio::runtime::Handle,
) -> io::Result<()> {
    use tao::event::Event;
    use tao::event_loop::{ControlFlow, EventLoopBuilder};
    #[cfg(target_os = "macos")]
    use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
    use tao::platform::run_return::EventLoopExtRunReturn;

    let mut event_loop = EventLoopBuilder::<TrayUserEvent>::with_user_event().build();

    #[cfg(target_os = "macos")]
    event_loop.set_activation_policy(ActivationPolicy::Accessory);

    let proxy = event_loop.create_proxy();

    let initial = controller.menu_model();

    let server_item = MenuItem::new(&initial.server_label, false, None);
    let whisper_item = MenuItem::new(&initial.whisper_label, false, None);
    let llama_item = MenuItem::new(&initial.llama_label, false, None);
    let vault_item = MenuItem::new(&initial.vault_label, false, None);
    let devices_item = MenuItem::new(&initial.devices_label, false, None);

    let open_admin_item = MenuItem::new("Open Admin UI", true, None);
    let open_qr_item = MenuItem::new("Pair New Device (QR)", true, None);
    let lock_now_item = MenuItem::new("Lock Journal Now", initial.can_lock_now, None);
    let quit_item = MenuItem::new("Quit Nightly Journal", true, None);

    let open_admin_id = open_admin_item.id().clone();
    let open_qr_id = open_qr_item.id().clone();
    let lock_now_id = lock_now_item.id().clone();
    let quit_id = quit_item.id().clone();

    let menu = Menu::new();
    menu.append_items(&[
        &server_item,
        &whisper_item,
        &llama_item,
        &vault_item,
        &devices_item,
        &PredefinedMenuItem::separator(),
        &open_admin_item,
        &open_qr_item,
        &lock_now_item,
        &PredefinedMenuItem::separator(),
        &quit_item,
    ])
    .map_err(|err| io::Error::other(format!("Failed to build tray menu: {err}")))?;

    let icon = build_tray_icon()
        .map_err(|err| io::Error::other(format!("Failed to build tray icon: {err}")))?;

    let mut tray_icon: Option<TrayIcon> = Some(
        TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip(&initial.tooltip)
            .with_icon(icon)
            .build()
            .map_err(|err| io::Error::other(format!("Failed to create native tray icon: {err}")))?,
    );

    let menu_proxy = proxy.clone();
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        let _ = menu_proxy.send_event(TrayUserEvent::MenuClick(event.id));
    }));

    // Background status refresher: probes sidecar readiness and pushes live menu updates.
    let poll_controller = Arc::clone(&controller);
    let poll_proxy = proxy.clone();
    runtime_handle.spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(2));
        loop {
            if *shutdown_rx.borrow() {
                let _ = poll_proxy.send_event(TrayUserEvent::Exit);
                break;
            }
            tokio::select! {
                _ = shutdown_rx.changed() => {}
                _ = interval.tick() => {
                    poll_controller.probe_sidecars().await;
                    let model = poll_controller.menu_model();
                    if poll_proxy.send_event(TrayUserEvent::Refresh(model)).is_err() {
                        break;
                    }
                }
            }
        }
    });

    let apply_model = move |model: &TrayMenuModel, tray: &Option<TrayIcon>| {
        server_item.set_text(&model.server_label);
        whisper_item.set_text(&model.whisper_label);
        llama_item.set_text(&model.llama_label);
        vault_item.set_text(&model.vault_label);
        devices_item.set_text(&model.devices_label);
        lock_now_item.set_enabled(model.can_lock_now);
        if let Some(icon) = tray
            && let Err(err) = icon.set_tooltip(Some(&model.tooltip))
        {
            error!("Failed to update tray tooltip: {err}");
        }
    };

    event_loop.run_return(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        if let Event::UserEvent(user_event) = event {
            match user_event {
                TrayUserEvent::Refresh(model) => {
                    apply_model(&model, &tray_icon);
                }
                TrayUserEvent::MenuClick(id) => {
                    if id == open_admin_id {
                        controller.handle_action(TrayAction::OpenAdminUi);
                    } else if id == open_qr_id {
                        controller.handle_action(TrayAction::OpenQrPairing);
                    } else if id == lock_now_id {
                        controller.handle_action(TrayAction::LockJournal);
                        let updated = controller.menu_model();
                        apply_model(&updated, &tray_icon);
                    } else if id == quit_id {
                        controller.handle_action(TrayAction::Quit);
                        tray_icon.take();
                        *control_flow = ControlFlow::Exit;
                    }
                }
                TrayUserEvent::Exit => {
                    tray_icon.take();
                    *control_flow = ControlFlow::Exit;
                }
            }
        }
    });

    MenuEvent::set_event_handler::<fn(MenuEvent)>(None);
    Ok(())
}
