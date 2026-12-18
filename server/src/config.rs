//! Runtime configuration loaded from environment variables and `.env`.

use std::env;
use std::path::PathBuf;
use std::time::Duration;

/// Maximum Recording duration in seconds (hard ceiling matching Python backend).
pub const MAX_RECORDING_SECONDS: f64 = 600.0;

/// Maximum JSON request body size in bytes (1 MiB).
pub const MAX_JSON_BODY_BYTES: usize = 1024 * 1024;

/// Maximum Recording upload size in bytes (50 MiB).
pub const MAX_RECORDING_UPLOAD_BYTES: usize = 50 * 1024 * 1024;

/// Default per-stage processing deadline in milliseconds (120 seconds).
pub const DEFAULT_PROCESS_TIMEOUT_MS: u64 = 120_000;

/// Configuration for a single managed AI sidecar (`whisper-server` or `llama-server`).
#[derive(Debug, Clone)]
pub struct SidecarConfig {
    pub name: String,
    pub base_url: String,
    pub health_path: String,
    pub fallback_health_path: Option<String>,
    pub binary_path: Option<PathBuf>,
    pub args: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub journals_dir: PathBuf,
    pub day_boundary_hour: u32,
    pub weekly_reviews_enabled: bool,
    pub host: String,
    pub port: u16,
    pub max_json_body_bytes: usize,
    pub max_recording_upload_bytes: usize,

    // Whisper sidecar
    pub whisper_server_url: String,
    pub whisper_server_bin: Option<PathBuf>,
    pub whisper_server_args: Vec<String>,
    pub whisper_language: String,
    pub whisper_device: String,
    pub min_recording_seconds: f64,
    pub whisper_timeout_ms: u64,

    // Llama sidecar
    pub llama_server_url: String,
    pub llama_server_bin: Option<PathBuf>,
    pub llama_server_args: Vec<String>,
    pub llama_model: String,
    pub llama_temperature: f32,
    pub process_timeout_ms: u64,

    // Sidecar supervisor timing
    pub sidecar_health_interval_ms: u64,
    pub sidecar_health_timeout_ms: u64,
    pub sidecar_restart_initial_backoff_ms: u64,
    pub sidecar_restart_max_backoff_ms: u64,
    pub sidecar_max_restarts: u32,

    // TLS / Local Root CA
    pub tls_enabled: bool,
    pub tls_cert_dir: PathBuf,

    // mDNS .local discovery
    pub mdns_enabled: bool,
    pub mdns_hostname: String,
    pub mdns_service_name: String,

    // QR device pairing
    pub pairing_token_ttl_secs: u64,

    // Opt-in passphrase encryption (ADR-0005)
    pub idle_lock_secs: u64,

    // Native system tray app (ADR-0007)
    pub tray_enabled: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            journals_dir: PathBuf::from("./journals"),
            day_boundary_hour: 4,
            weekly_reviews_enabled: false,
            host: "127.0.0.1".to_string(),
            port: 8000,
            max_json_body_bytes: MAX_JSON_BODY_BYTES,
            max_recording_upload_bytes: MAX_RECORDING_UPLOAD_BYTES,

            whisper_server_url: "http://127.0.0.1:8178".to_string(),
            whisper_server_bin: None,
            whisper_server_args: Vec::new(),
            whisper_language: "en".to_string(),
            whisper_device: "auto".to_string(),
            min_recording_seconds: 2.0,
            whisper_timeout_ms: DEFAULT_PROCESS_TIMEOUT_MS,

            llama_server_url: "http://127.0.0.1:8080".to_string(),
            llama_server_bin: None,
            llama_server_args: Vec::new(),
            llama_model: String::new(),
            llama_temperature: 0.5,
            process_timeout_ms: DEFAULT_PROCESS_TIMEOUT_MS,

            sidecar_health_interval_ms: 2_000,
            sidecar_health_timeout_ms: 1_500,
            sidecar_restart_initial_backoff_ms: 500,
            sidecar_restart_max_backoff_ms: 30_000,
            sidecar_max_restarts: 5,

            tls_enabled: true,
            tls_cert_dir: PathBuf::from("./certs"),

            mdns_enabled: true,
            mdns_hostname: "nightly-journal.local".to_string(),
            mdns_service_name: "Nightly Journal".to_string(),

            pairing_token_ttl_secs: crate::auth::DEFAULT_PAIRING_TOKEN_TTL_SECS,

            idle_lock_secs: crate::vault::DEFAULT_IDLE_LOCK_SECS,

            tray_enabled: true,
        }
    }
}

impl Settings {
    pub fn whisper_sidecar(&self) -> SidecarConfig {
        SidecarConfig {
            name: "whisper-server".to_string(),
            base_url: self.whisper_server_url.clone(),
            health_path: "/health".to_string(),
            fallback_health_path: Some("/".to_string()),
            binary_path: self.whisper_server_bin.clone(),
            args: self.whisper_server_args.clone(),
        }
    }

    pub fn llama_sidecar(&self) -> SidecarConfig {
        SidecarConfig {
            name: "llama-server".to_string(),
            base_url: self.llama_server_url.clone(),
            health_path: "/health".to_string(),
            fallback_health_path: None,
            binary_path: self.llama_server_bin.clone(),
            args: self.llama_server_args.clone(),
        }
    }

    pub fn health_interval(&self) -> Duration {
        Duration::from_millis(self.sidecar_health_interval_ms)
    }

    pub fn health_timeout(&self) -> Duration {
        Duration::from_millis(self.sidecar_health_timeout_ms)
    }

    pub fn restart_initial_backoff(&self) -> Duration {
        Duration::from_millis(self.sidecar_restart_initial_backoff_ms)
    }

    pub fn restart_max_backoff(&self) -> Duration {
        Duration::from_millis(self.sidecar_restart_max_backoff_ms)
    }

    /// Load configuration from `.env` (if present) and process environment variables.
    pub fn from_env() -> Result<Self, String> {
        let _ = dotenvy::dotenv();

        let mut settings = Self::default();

        if let Ok(val) = env::var("JOURNALS_DIR") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                settings.journals_dir = PathBuf::from(trimmed);
            }
        }

        if let Ok(val) = env::var("DAY_BOUNDARY_HOUR") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                let parsed: u32 = trimmed.parse().map_err(|_| {
                    format!("DAY_BOUNDARY_HOUR must be an integer 0..=23, got '{trimmed}'")
                })?;
                if parsed > 23 {
                    return Err(format!("DAY_BOUNDARY_HOUR must be 0..=23, got {parsed}"));
                }
                settings.day_boundary_hour = parsed;
            }
        }

        if let Ok(val) = env::var("WEEKLY_REVIEWS_ENABLED") {
            settings.weekly_reviews_enabled = parse_bool("WEEKLY_REVIEWS_ENABLED", &val)?;
        }

        if let Ok(val) = env::var("BACKEND_HOST") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                settings.host = trimmed.to_string();
            }
        }

        if let Ok(val) = env::var("BACKEND_PORT") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                settings.port = trimmed
                    .parse()
                    .map_err(|_| format!("BACKEND_PORT must be a valid port, got '{trimmed}'"))?;
            }
        }

        if let Ok(val) = env::var("MAX_JSON_BODY_BYTES") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                let parsed: usize = trimmed.parse().map_err(|_| {
                    format!("MAX_JSON_BODY_BYTES must be a positive integer, got '{trimmed}'")
                })?;
                if parsed == 0 {
                    return Err("MAX_JSON_BODY_BYTES must be at least 1".to_string());
                }
                settings.max_json_body_bytes = parsed;
            }
        }

        if let Ok(val) = env::var("MAX_RECORDING_UPLOAD_BYTES") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                let parsed: usize = trimmed.parse().map_err(|_| {
                    format!(
                        "MAX_RECORDING_UPLOAD_BYTES must be a positive integer, got '{trimmed}'"
                    )
                })?;
                if parsed == 0 {
                    return Err("MAX_RECORDING_UPLOAD_BYTES must be at least 1".to_string());
                }
                settings.max_recording_upload_bytes = parsed;
            }
        }

        if let Ok(val) = env::var("WHISPER_SERVER_URL") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                settings.whisper_server_url = trimmed.to_string();
            }
        }

        if let Ok(val) = env::var("WHISPER_SERVER_BIN") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                settings.whisper_server_bin = Some(PathBuf::from(trimmed));
            }
        }

        if let Ok(val) = env::var("WHISPER_SERVER_ARGS") {
            settings.whisper_server_args = split_cli_args(&val)?;
        }

        if let Ok(val) = env::var("WHISPER_LANGUAGE") {
            settings.whisper_language = val.trim().to_string();
        }

        if let Ok(val) = env::var("WHISPER_DEVICE") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                settings.whisper_device = trimmed.to_string();
            }
        }

        if let Ok(val) = env::var("MIN_RECORDING_SECONDS") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                let parsed: f64 = trimmed.parse().map_err(|_| {
                    format!("MIN_RECORDING_SECONDS must be a non-negative number, got '{trimmed}'")
                })?;
                if !parsed.is_finite() || parsed < 0.0 {
                    return Err(format!(
                        "MIN_RECORDING_SECONDS must be a non-negative number, got '{trimmed}'"
                    ));
                }
                settings.min_recording_seconds = parsed;
            }
        }

        if let Ok(val) = env::var("WHISPER_TIMEOUT_MS") {
            settings.whisper_timeout_ms = parse_positive_u64("WHISPER_TIMEOUT_MS", &val)?;
        }

        if let Ok(val) = env::var("LLAMA_SERVER_URL") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                settings.llama_server_url = trimmed.to_string();
            }
        }

        if let Ok(val) = env::var("LLAMA_SERVER_BIN") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                settings.llama_server_bin = Some(PathBuf::from(trimmed));
            }
        }

        if let Ok(val) = env::var("LLAMA_SERVER_ARGS") {
            settings.llama_server_args = split_cli_args(&val)?;
        }

        if let Ok(val) = env::var("LLAMA_MODEL") {
            settings.llama_model = val.trim().to_string();
        }

        if let Ok(val) = env::var("LLAMA_TEMPERATURE") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                let parsed: f32 = trimmed.parse().map_err(|_| {
                    format!("LLAMA_TEMPERATURE must be a valid number, got '{trimmed}'")
                })?;
                if !parsed.is_finite() || parsed < 0.0 {
                    return Err(format!(
                        "LLAMA_TEMPERATURE must be a non-negative number, got '{trimmed}'"
                    ));
                }
                settings.llama_temperature = parsed;
            }
        }

        if let Ok(val) = env::var("PROCESS_TIMEOUT_MS") {
            settings.process_timeout_ms = parse_positive_u64("PROCESS_TIMEOUT_MS", &val)?;
        }

        if let Ok(val) = env::var("SIDECAR_HEALTH_INTERVAL_MS") {
            settings.sidecar_health_interval_ms =
                parse_positive_u64("SIDECAR_HEALTH_INTERVAL_MS", &val)?;
        }

        if let Ok(val) = env::var("SIDECAR_HEALTH_TIMEOUT_MS") {
            settings.sidecar_health_timeout_ms =
                parse_positive_u64("SIDECAR_HEALTH_TIMEOUT_MS", &val)?;
        }

        if let Ok(val) = env::var("SIDECAR_RESTART_INITIAL_BACKOFF_MS") {
            settings.sidecar_restart_initial_backoff_ms =
                parse_positive_u64("SIDECAR_RESTART_INITIAL_BACKOFF_MS", &val)?;
        }

        if let Ok(val) = env::var("SIDECAR_RESTART_MAX_BACKOFF_MS") {
            settings.sidecar_restart_max_backoff_ms =
                parse_positive_u64("SIDECAR_RESTART_MAX_BACKOFF_MS", &val)?;
        }

        if let Ok(val) = env::var("SIDECAR_MAX_RESTARTS") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                settings.sidecar_max_restarts = trimmed.parse().map_err(|_| {
                    format!("SIDECAR_MAX_RESTARTS must be a non-negative integer, got '{trimmed}'")
                })?;
            }
        }

        if let Ok(val) = env::var("TLS_ENABLED") {
            settings.tls_enabled = parse_bool("TLS_ENABLED", &val)?;
        }

        if let Ok(val) = env::var("TLS_CERT_DIR") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                settings.tls_cert_dir = PathBuf::from(trimmed);
            }
        }

        if let Ok(val) = env::var("MDNS_ENABLED") {
            settings.mdns_enabled = parse_bool("MDNS_ENABLED", &val)?;
        }

        if let Ok(val) = env::var("MDNS_HOSTNAME") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                settings.mdns_hostname = trimmed.to_string();
            }
        }

        if let Ok(val) = env::var("MDNS_SERVICE_NAME") {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                settings.mdns_service_name = trimmed.to_string();
            }
        }

        if let Ok(val) = env::var("PAIRING_TOKEN_TTL_SECS") {
            settings.pairing_token_ttl_secs = parse_positive_u64("PAIRING_TOKEN_TTL_SECS", &val)?;
        }

        if let Ok(val) = env::var("IDLE_LOCK_SECS") {
            settings.idle_lock_secs = parse_positive_u64("IDLE_LOCK_SECS", &val)?;
        }

        if let Ok(val) = env::var("TRAY_ENABLED") {
            settings.tray_enabled = parse_bool("TRAY_ENABLED", &val)?;
        }

        Ok(settings)
    }
}

fn parse_bool(name: &str, raw: &str) -> Result<bool, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        other => Err(format!(
            "{name} must be a boolean (true/false), got '{other}'"
        )),
    }
}

fn parse_positive_u64(name: &str, raw: &str) -> Result<u64, String> {
    let trimmed = raw.trim();
    let parsed: u64 = trimmed
        .parse()
        .map_err(|_| format!("{name} must be a positive integer, got '{trimmed}'"))?;
    if parsed == 0 {
        return Err(format!("{name} must be at least 1"));
    }
    Ok(parsed)
}

/// Split a CLI argument string supporting single and double quotes.
pub fn split_cli_args(raw: &str) -> Result<Vec<String>, String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut has_token = false;

    for ch in raw.chars() {
        if in_single {
            if ch == '\'' {
                in_single = false;
            } else {
                current.push(ch);
            }
        } else if in_double {
            if ch == '"' {
                in_double = false;
            } else {
                current.push(ch);
            }
        } else {
            match ch {
                '\'' => {
                    in_single = true;
                    has_token = true;
                }
                '"' => {
                    in_double = true;
                    has_token = true;
                }
                c if c.is_whitespace() => {
                    if has_token {
                        args.push(std::mem::take(&mut current));
                        has_token = false;
                    }
                }
                c => {
                    current.push(c);
                    has_token = true;
                }
            }
        }
    }

    if in_single || in_double {
        return Err(format!("Unterminated quote in sidecar args: {raw}"));
    }
    if has_token {
        args.push(current);
    }
    Ok(args)
}
