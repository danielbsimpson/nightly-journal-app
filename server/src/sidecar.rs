//! Platform-agnostic AI sidecar supervisor for `whisper-server` and `llama-server`.
//!
//! When a sidecar binary path is configured, the supervisor spawns it as a child
//! process, polls its HTTP health endpoint, restarts it with exponential backoff
//! on unexpected crashes, and terminates it cleanly on shutdown. When no binary
//! path is configured, the supervisor still probes the configured URL so external
//! or test mock servers work identically.

use std::process::Stdio;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use serde::Serialize;
use tokio::process::{Child, Command};
use tokio::sync::{Mutex, watch};
use tokio::task::JoinHandle;
use tracing::{error, info, warn};

use crate::config::{Settings, SidecarConfig};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidecarKind {
    Whisper,
    Llama,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SidecarReadiness {
    pub transcription: bool,
    pub processing: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SidecarStatus {
    pub name: String,
    pub managed: bool,
    pub running: bool,
    pub ready: bool,
    pub restart_count: u32,
    pub consecutive_failures: u32,
    pub last_error: Option<String>,
}

impl SidecarStatus {
    fn new(config: &SidecarConfig) -> Self {
        Self {
            name: config.name.clone(),
            managed: config.binary_path.is_some(),
            running: false,
            ready: false,
            restart_count: 0,
            consecutive_failures: 0,
            last_error: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SupervisorTiming {
    pub health_interval: Duration,
    pub health_timeout: Duration,
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
    pub max_restarts: u32,
}

impl SupervisorTiming {
    pub fn from_settings(settings: &Settings) -> Self {
        Self {
            health_interval: settings.health_interval(),
            health_timeout: settings.health_timeout(),
            initial_backoff: settings.restart_initial_backoff(),
            max_backoff: settings.restart_max_backoff(),
            max_restarts: settings.sidecar_max_restarts,
        }
    }
}

struct ManagedSidecar {
    config: SidecarConfig,
    status: Arc<RwLock<SidecarStatus>>,
}

/// Supervises both `whisper-server` and `llama-server` sidecars independently.
pub struct SidecarSupervisor {
    client: reqwest::Client,
    timing: SupervisorTiming,
    whisper: ManagedSidecar,
    llama: ManagedSidecar,
    shutdown_tx: watch::Sender<bool>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

impl SidecarSupervisor {
    pub fn from_settings(settings: &Settings) -> Self {
        Self::start(
            settings.whisper_sidecar(),
            settings.llama_sidecar(),
            SupervisorTiming::from_settings(settings),
        )
    }

    pub fn start(
        whisper_cfg: SidecarConfig,
        llama_cfg: SidecarConfig,
        timing: SupervisorTiming,
    ) -> Self {
        let client = reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        let (shutdown_tx, shutdown_rx) = watch::channel(false);

        let whisper_status = Arc::new(RwLock::new(SidecarStatus::new(&whisper_cfg)));
        let llama_status = Arc::new(RwLock::new(SidecarStatus::new(&llama_cfg)));

        let mut tasks = Vec::new();
        if whisper_cfg.binary_path.is_some() {
            tasks.push(spawn_sidecar_loop(
                whisper_cfg.clone(),
                Arc::clone(&whisper_status),
                client.clone(),
                timing.clone(),
                shutdown_rx.clone(),
            ));
        }
        if llama_cfg.binary_path.is_some() {
            tasks.push(spawn_sidecar_loop(
                llama_cfg.clone(),
                Arc::clone(&llama_status),
                client.clone(),
                timing.clone(),
                shutdown_rx,
            ));
        }

        Self {
            client,
            timing,
            whisper: ManagedSidecar {
                config: whisper_cfg,
                status: whisper_status,
            },
            llama: ManagedSidecar {
                config: llama_cfg,
                status: llama_status,
            },
            shutdown_tx,
            tasks: Mutex::new(tasks),
        }
    }

    /// Snapshot the current supervisor status for a sidecar.
    pub fn status(&self, kind: SidecarKind) -> SidecarStatus {
        let lock = match kind {
            SidecarKind::Whisper => &self.whisper.status,
            SidecarKind::Llama => &self.llama.status,
        };
        lock.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Perform a live parallel health probe against both sidecars and update cached readiness.
    pub async fn probe_readiness(&self) -> SidecarReadiness {
        let (transcription, processing) = tokio::join!(
            probe_http_health(
                &self.client,
                &self.whisper.config,
                self.timing.health_timeout,
            ),
            probe_http_health(
                &self.client,
                &self.llama.config,
                self.timing.health_timeout,
            ),
        );

        update_cached_readiness(&self.whisper.status, transcription);
        update_cached_readiness(&self.llama.status, processing);

        SidecarReadiness {
            transcription,
            processing,
        }
    }

    /// Signal all managed sidecars to stop and await their termination.
    pub async fn shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
        let handles: Vec<JoinHandle<()>> = {
            let mut guard = self.tasks.lock().await;
            std::mem::take(&mut *guard)
        };
        for handle in handles {
            let _ = handle.await;
        }
    }
}

impl Drop for SidecarSupervisor {
    fn drop(&mut self) {
        let _ = self.shutdown_tx.send(true);
    }
}

fn spawn_sidecar_loop(
    config: SidecarConfig,
    status: Arc<RwLock<SidecarStatus>>,
    client: reqwest::Client,
    timing: SupervisorTiming,
    mut shutdown_rx: watch::Receiver<bool>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let Some(binary_path) = config.binary_path.clone() else {
            return;
        };

        let mut consecutive_failures: u32 = 0;

        loop {
            if *shutdown_rx.borrow() {
                break;
            }

            info!(
                "Starting managed sidecar {} ({})",
                config.name,
                binary_path.display()
            );

            let child_result = Command::new(&binary_path)
                .args(&config.args)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn();

            let mut child = match child_result {
                Ok(child) => {
                    let mut st = status.write().unwrap_or_else(|e| e.into_inner());
                    st.running = true;
                    st.ready = false;
                    child
                }
                Err(err) => {
                    error!(
                        "Failed to start sidecar {} ({}): {}",
                        config.name,
                        binary_path.display(),
                        err
                    );
                    consecutive_failures = consecutive_failures.saturating_add(1);
                    {
                        let mut st = status.write().unwrap_or_else(|e| e.into_inner());
                        st.running = false;
                        st.ready = false;
                        st.consecutive_failures = consecutive_failures;
                        st.last_error = Some(format!("Failed to spawn: {err}"));
                    }
                    if consecutive_failures > timing.max_restarts {
                        error!(
                            "Sidecar {} exceeded max restart attempts ({}); stopping retries.",
                            config.name, timing.max_restarts
                        );
                        let _ = shutdown_rx.changed().await;
                        break;
                    }
                    {
                        let mut st = status.write().unwrap_or_else(|e| e.into_inner());
                        st.restart_count = st.restart_count.saturating_add(1);
                    }
                    let delay = compute_backoff(
                        timing.initial_backoff,
                        timing.max_backoff,
                        consecutive_failures,
                    );
                    if wait_backoff_or_shutdown(delay, &mut shutdown_rx).await {
                        break;
                    }
                    continue;
                }
            };

            let mut ticker = tokio::time::interval(timing.health_interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

            let exited_unexpectedly = loop {
                tokio::select! {
                    changed = shutdown_rx.changed() => {
                        if changed.is_err() || *shutdown_rx.borrow() {
                            stop_child(&config.name, &mut child).await;
                            let mut st = status.write().unwrap_or_else(|e| e.into_inner());
                            st.running = false;
                            st.ready = false;
                            break false;
                        }
                    }
                    exit_res = child.wait() => {
                        let msg = match exit_res {
                            Ok(code) => format!("Exited unexpectedly with {code}"),
                            Err(err) => format!("Wait error: {err}"),
                        };
                        warn!("Sidecar {} {}", config.name, msg);
                        let mut st = status.write().unwrap_or_else(|e| e.into_inner());
                        st.running = false;
                        st.ready = false;
                        st.last_error = Some(msg);
                        break true;
                    }
                    _ = ticker.tick() => {
                        let healthy = probe_http_health(&client, &config, timing.health_timeout).await;
                        let mut st = status.write().unwrap_or_else(|e| e.into_inner());
                        st.ready = healthy;
                        if healthy {
                            consecutive_failures = 0;
                            st.consecutive_failures = 0;
                            st.last_error = None;
                        }
                    }
                }
            };

            if !exited_unexpectedly || *shutdown_rx.borrow() {
                break;
            }

            consecutive_failures = consecutive_failures.saturating_add(1);
            if consecutive_failures > timing.max_restarts {
                error!(
                    "Sidecar {} crashed {} times; reached max restart limit ({}).",
                    config.name, consecutive_failures, timing.max_restarts
                );
                {
                    let mut st = status.write().unwrap_or_else(|e| e.into_inner());
                    st.consecutive_failures = consecutive_failures;
                }
                let _ = shutdown_rx.changed().await;
                break;
            }

            {
                let mut st = status.write().unwrap_or_else(|e| e.into_inner());
                st.consecutive_failures = consecutive_failures;
                st.restart_count = st.restart_count.saturating_add(1);
            }

            let delay = compute_backoff(
                timing.initial_backoff,
                timing.max_backoff,
                consecutive_failures,
            );
            warn!(
                "Restarting sidecar {} in {:?} (attempt {}/{})",
                config.name, delay, consecutive_failures, timing.max_restarts
            );
            if wait_backoff_or_shutdown(delay, &mut shutdown_rx).await {
                break;
            }
        }
    })
}

fn update_cached_readiness(status: &RwLock<SidecarStatus>, ready: bool) {
    let mut st = status.write().unwrap_or_else(|e| e.into_inner());
    st.ready = ready;
    if !st.managed {
        st.running = ready;
    }
}

async fn stop_child(name: &str, child: &mut Child) {
    info!("Stopping managed sidecar {}", name);
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        let _ = std::process::Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status();
        if tokio::time::timeout(Duration::from_secs(2), child.wait())
            .await
            .is_ok()
        {
            return;
        }
    }
    let _ = child.start_kill();
    let _ = tokio::time::timeout(Duration::from_secs(3), child.wait()).await;
}

fn compute_backoff(initial: Duration, max: Duration, attempt: u32) -> Duration {
    let shift = attempt.saturating_sub(1).min(16);
    let multiplier = 1u32 << shift;
    initial.saturating_mul(multiplier).min(max)
}

async fn wait_backoff_or_shutdown(delay: Duration, shutdown_rx: &mut watch::Receiver<bool>) -> bool {
    tokio::select! {
        _ = tokio::time::sleep(delay) => *shutdown_rx.borrow(),
        changed = shutdown_rx.changed() => changed.is_err() || *shutdown_rx.borrow(),
    }
}

/// Probe a sidecar's HTTP health endpoint without blocking on unreachable hosts.
pub async fn probe_http_health(
    client: &reqwest::Client,
    config: &SidecarConfig,
    timeout: Duration,
) -> bool {
    let base = config.base_url.trim_end_matches('/');
    let primary = format!("{base}{}", config.health_path);

    match client.get(&primary).timeout(timeout).send().await {
        Ok(resp) if resp.status().is_success() => return true,
        Ok(resp) if resp.status().as_u16() == 404 => {
            if let Some(ref fallback) = config.fallback_health_path {
                let fallback_url = format!("{base}{fallback}");
                return matches!(
                    client.get(&fallback_url).timeout(timeout).send().await,
                    Ok(r) if r.status().is_success()
                );
            }
            return false;
        }
        _ => false,
    }
}
