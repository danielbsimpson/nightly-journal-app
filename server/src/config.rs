//! Runtime configuration loaded from environment variables and `.env`.

use std::env;
use std::path::PathBuf;

/// Maximum Recording duration in seconds (hard ceiling matching Python backend).
pub const MAX_RECORDING_SECONDS: f64 = 600.0;

/// Maximum JSON request body size in bytes (1 MiB).
pub const MAX_JSON_BODY_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Settings {
    pub journals_dir: PathBuf,
    pub day_boundary_hour: u32,
    pub host: String,
    pub port: u16,
    pub max_json_body_bytes: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            journals_dir: PathBuf::from("./journals"),
            day_boundary_hour: 4,
            host: "127.0.0.1".to_string(),
            port: 8000,
            max_json_body_bytes: MAX_JSON_BODY_BYTES,
        }
    }
}

impl Settings {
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
                let parsed: u32 = trimmed
                    .parse()
                    .map_err(|_| format!("DAY_BOUNDARY_HOUR must be an integer 0..=23, got '{trimmed}'"))?;
                if parsed > 23 {
                    return Err(format!("DAY_BOUNDARY_HOUR must be 0..=23, got {parsed}"));
                }
                settings.day_boundary_hour = parsed;
            }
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
                let parsed: usize = trimmed
                    .parse()
                    .map_err(|_| format!("MAX_JSON_BODY_BYTES must be a positive integer, got '{trimmed}'"))?;
                if parsed == 0 {
                    return Err("MAX_JSON_BODY_BYTES must be at least 1".to_string());
                }
                settings.max_json_body_bytes = parsed;
            }
        }

        Ok(settings)
    }
}
