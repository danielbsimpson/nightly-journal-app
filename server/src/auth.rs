//! One-time QR pairing tokens, long-lived revocable device sessions (cookie & Bearer),
//! hashed token persistence, and loopback localhost boundary enforcement (ADR-0006, ADR-0007).

use std::fs;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Request, header};
use base64::Engine;
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Cookie name used by the embedded iOS PWA for device session authentication.
pub const SESSION_COOKIE_NAME: &str = "nj_device_session";

/// Default one-time QR pairing token lifetime in seconds (5 minutes).
pub const DEFAULT_PAIRING_TOKEN_TTL_SECS: u64 = 300;

/// Device session cookie max-age (1 year in seconds; revoked explicitly on the server).
const SESSION_COOKIE_MAX_AGE_SECS: u64 = 365 * 24 * 3600;

/// Maximum length of a paired device label.
pub const MAX_DEVICE_LABEL_CHARS: usize = 80;

const DEVICES_FILE_NAME: &str = "devices.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PairedDeviceSummary {
    pub id: Uuid,
    pub label: String,
    pub paired_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PairedDeviceRecord {
    id: Uuid,
    label: String,
    token_hash: String,
    paired_at: DateTime<Utc>,
    last_seen_at: DateTime<Utc>,
    #[serde(default)]
    revoked_at: Option<DateTime<Utc>>,
}

impl PairedDeviceRecord {
    fn to_summary(&self) -> PairedDeviceSummary {
        PairedDeviceSummary {
            id: self.id,
            label: self.label.clone(),
            paired_at: self.paired_at,
            last_seen_at: self.last_seen_at,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct PersistedDevices {
    devices: Vec<PairedDeviceRecord>,
}

#[derive(Debug, Clone)]
struct PendingPairingToken {
    token_hash: String,
    default_label: Option<String>,
    expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct IssuedPairingToken {
    pub raw_token: String,
    pub expires_at: DateTime<Utc>,
    pub ttl_seconds: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingError {
    InvalidOrExpired,
    Storage(String),
}

/// Thread-safe store for short-lived one-time pairing tokens and persisted revocable devices.
pub struct DeviceAuthStore {
    store_path: PathBuf,
    state: RwLock<AuthStoreState>,
}

#[derive(Default)]
struct AuthStoreState {
    pending_tokens: Vec<PendingPairingToken>,
    devices: Vec<PairedDeviceRecord>,
}

impl DeviceAuthStore {
    /// Load persisted device sessions from `auth_dir/devices.json` if present.
    /// The directory is created lazily when the first paired device is persisted.
    pub fn load_or_create(auth_dir: &Path) -> io::Result<Self> {
        let store_path = auth_dir.join(DEVICES_FILE_NAME);
        let devices = if store_path.exists() {
            let raw = fs::read_to_string(&store_path)?;
            let parsed: PersistedDevices = serde_json::from_str(&raw).map_err(|err| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Failed to parse {}: {err}", store_path.display()),
                )
            })?;
            parsed.devices
        } else {
            Vec::new()
        };

        Ok(Self {
            store_path,
            state: RwLock::new(AuthStoreState {
                pending_tokens: Vec::new(),
                devices,
            }),
        })
    }

    /// Generate a short-lived, single-use pairing token stored hashed in memory.
    pub fn create_pairing_token(
        &self,
        now: DateTime<Utc>,
        default_label: Option<&str>,
        ttl_seconds: u64,
    ) -> IssuedPairingToken {
        let ttl = ttl_seconds.max(1);
        let raw_token = generate_random_token();
        let token_hash = hash_token(&raw_token);
        let expires_at = now + Duration::seconds(ttl as i64);
        let clean_label = default_label.and_then(sanitize_optional_label);

        let mut guard = self.state.write().unwrap_or_else(|e| e.into_inner());
        guard.pending_tokens.retain(|t| now < t.expires_at);
        guard.pending_tokens.push(PendingPairingToken {
            token_hash,
            default_label: clean_label,
            expires_at,
        });

        IssuedPairingToken {
            raw_token,
            expires_at,
            ttl_seconds: ttl,
        }
    }

    /// Consume a valid, unexpired one-time pairing token and issue a persisted device token.
    pub fn exchange_pairing_token(
        &self,
        raw_pairing_token: &str,
        requested_label: Option<&str>,
        now: DateTime<Utc>,
    ) -> Result<(String, PairedDeviceSummary), PairingError> {
        let trimmed = raw_pairing_token.trim();
        if trimmed.is_empty() {
            return Err(PairingError::InvalidOrExpired);
        }
        let incoming_hash = hash_token(trimmed);

        let mut guard = self.state.write().unwrap_or_else(|e| e.into_inner());
        // Purge expired tokens before matching.
        guard.pending_tokens.retain(|t| now < t.expires_at);

        let match_idx = guard
            .pending_tokens
            .iter()
            .position(|t| constant_time_eq_hex(&t.token_hash, &incoming_hash));

        let Some(idx) = match_idx else {
            return Err(PairingError::InvalidOrExpired);
        };

        // Immediately invalidate upon use (single-use).
        let pending = guard.pending_tokens.swap_remove(idx);

        let label = requested_label
            .and_then(sanitize_optional_label)
            .or(pending.default_label)
            .unwrap_or_else(|| "Paired Device".to_string());

        let raw_device_token = generate_random_token();
        let device_record = PairedDeviceRecord {
            id: Uuid::new_v4(),
            label,
            token_hash: hash_token(&raw_device_token),
            paired_at: now,
            last_seen_at: now,
            revoked_at: None,
        };
        let summary = device_record.to_summary();
        guard.devices.push(device_record);

        if let Err(err) = persist_devices(&self.store_path, &guard.devices) {
            // Roll back in-memory device if persistence failed.
            guard.devices.pop();
            return Err(PairingError::Storage(err.to_string()));
        }

        Ok((raw_device_token, summary))
    }

    /// Authenticate a raw device token (from cookie or Bearer header), updating `last_seen_at`.
    pub fn authenticate(
        &self,
        raw_token: &str,
        now: DateTime<Utc>,
    ) -> Option<PairedDeviceSummary> {
        let trimmed = raw_token.trim();
        if trimmed.is_empty() {
            return None;
        }
        let incoming_hash = hash_token(trimmed);

        let mut guard = self.state.write().unwrap_or_else(|e| e.into_inner());
        let mut matched_idx = None;
        for (idx, device) in guard.devices.iter().enumerate() {
            if device.revoked_at.is_none()
                && constant_time_eq_hex(&device.token_hash, &incoming_hash)
            {
                matched_idx = Some(idx);
            }
        }

        let idx = matched_idx?;
        guard.devices[idx].last_seen_at = now;
        let summary = guard.devices[idx].to_summary();
        let _ = persist_devices(&self.store_path, &guard.devices);
        Some(summary)
    }

    /// List all active (non-revoked) paired devices, newest first.
    pub fn list_active_devices(&self) -> Vec<PairedDeviceSummary> {
        let guard = self.state.read().unwrap_or_else(|e| e.into_inner());
        let mut active: Vec<PairedDeviceSummary> = guard
            .devices
            .iter()
            .filter(|d| d.revoked_at.is_none())
            .map(PairedDeviceRecord::to_summary)
            .collect();
        active.sort_by(|a, b| b.paired_at.cmp(&a.paired_at));
        active
    }

    /// Immediately revoke a paired device by ID, invalidating both its cookie and Bearer token.
    pub fn revoke_device(&self, device_id: Uuid, now: DateTime<Utc>) -> io::Result<bool> {
        let mut guard = self.state.write().unwrap_or_else(|e| e.into_inner());
        let Some(device) = guard
            .devices
            .iter_mut()
            .find(|d| d.id == device_id && d.revoked_at.is_none())
        else {
            return Ok(false);
        };
        device.revoked_at = Some(now);
        persist_devices(&self.store_path, &guard.devices)?;
        Ok(true)
    }
}

/// Generate a 256-bit cryptographically random URL-safe token (43 base64url chars, no padding).
pub fn generate_random_token() -> String {
    // Combine three OS-CSPRNG UUID v4 values (366 bits of CSPRNG entropy) through SHA-256
    // to yield a uniform 256-bit secret without requiring additional crate dependencies.
    let mut hasher = Sha256::new();
    hasher.update(Uuid::new_v4().as_bytes());
    hasher.update(Uuid::new_v4().as_bytes());
    hasher.update(Uuid::new_v4().as_bytes());
    let digest = hasher.finalize();
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest)
}

/// Hash a raw token using SHA-256, returning lowercase hex.
pub fn hash_token(raw_token: &str) -> String {
    let digest = Sha256::digest(raw_token.as_bytes());
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

fn constant_time_eq_hex(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn sanitize_optional_label(raw: &str) -> Option<String> {
    let collapsed: String = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let trimmed = collapsed.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(trimmed.chars().take(MAX_DEVICE_LABEL_CHARS).collect())
}

fn persist_devices(path: &Path, devices: &[PairedDeviceRecord]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let payload = PersistedDevices {
        devices: devices.to_vec(),
    };
    let serialized = serde_json::to_vec_pretty(&payload)
        .map_err(|err| io::Error::other(format!("Failed to serialize device store: {err}")))?;
    let tmp_path = path.with_extension("json.tmp");
    fs::write(&tmp_path, serialized)?;
    fs::rename(&tmp_path, path)?;
    Ok(())
}

/// Build the `Set-Cookie` header value for a paired iOS PWA session.
pub fn build_session_cookie_header(raw_token: &str) -> String {
    format!(
        "{SESSION_COOKIE_NAME}={raw_token}; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age={SESSION_COOKIE_MAX_AGE_SECS}"
    )
}

/// Result of inspecting the `Authorization` header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BearerHeader {
    Missing,
    Token(String),
    Malformed,
}

/// Extract a `Bearer <token>` credential from the `Authorization` header.
pub fn extract_bearer_header(headers: &HeaderMap) -> BearerHeader {
    let Some(value) = headers.get(header::AUTHORIZATION) else {
        return BearerHeader::Missing;
    };
    let Ok(raw) = value.to_str() else {
        return BearerHeader::Malformed;
    };
    let trimmed = raw.trim();
    let Some((scheme, rest)) = trimmed.split_once(' ') else {
        return BearerHeader::Malformed;
    };
    if !scheme.eq_ignore_ascii_case("bearer") {
        return BearerHeader::Malformed;
    }
    let token = rest.trim();
    if token.is_empty() {
        BearerHeader::Malformed
    } else {
        BearerHeader::Token(token.to_string())
    }
}

/// Extract the `nj_device_session` cookie value from `Cookie` request headers.
pub fn extract_session_cookie(headers: &HeaderMap) -> Option<String> {
    for header_val in headers.get_all(header::COOKIE) {
        let Ok(raw) = header_val.to_str() else {
            continue;
        };
        for part in raw.split(';') {
            let trimmed = part.trim();
            if let Some((name, val)) = trimmed.split_once('=')
                && name.trim() == SESSION_COOKIE_NAME
            {
                let token = val.trim();
                if !token.is_empty() {
                    return Some(token.to_string());
                }
            }
        }
    }
    None
}

/// Determine whether a request originated directly from loopback localhost.
///
/// Enforces all three checks:
/// 1. No reverse-proxy forwarding headers (`X-Forwarded-For`, `Forwarded`, `X-Real-IP`).
/// 2. When TCP `ConnectInfo<SocketAddr>` is present, the peer IP must be loopback (`127.0.0.1` / `::1`).
/// 3. When a `Host` header is present, its host must be loopback (`localhost`, `127.0.0.1`, or `::1`),
///    blocking DNS rebinding and allowing LAN-hostname HTTPS tests to exercise non-localhost boundaries.
pub fn is_loopback_request<B>(req: &Request<B>) -> bool {
    let headers = req.headers();
    if headers.contains_key("x-forwarded-for")
        || headers.contains_key("forwarded")
        || headers.contains_key("x-real-ip")
    {
        return false;
    }

    if let Some(ConnectInfo(addr)) = req.extensions().get::<ConnectInfo<SocketAddr>>()
        && !is_loopback_ip(addr.ip())
    {
        return false;
    }

    if let Some(host_val) = headers.get(header::HOST) {
        let Ok(host_str) = host_val.to_str() else {
            return false;
        };
        if !is_loopback_host_header(host_str) {
            return false;
        }
    }

    true
}

/// Return `true` if `origin` is a valid `http://` or `https://` origin whose host is loopback.
pub fn is_loopback_origin(origin: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(origin) else {
        return false;
    };
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    is_loopback_host_header(host)
}

fn is_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
    }
}

fn is_loopback_host_header(raw_host: &str) -> bool {
    let trimmed = raw_host.trim();
    if trimmed.is_empty() {
        return false;
    }

    let host_only = if let Some(rest) = trimmed.strip_prefix('[') {
        match rest.split_once(']') {
            Some((v6, after)) if after.is_empty() || after.starts_with(':') => v6,
            _ => return false,
        }
    } else {
        trimmed.split(':').next().unwrap_or("")
    };

    if host_only.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host_only
        .parse::<IpAddr>()
        .map(is_loopback_ip)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use tempfile::TempDir;

    #[test]
    fn pairing_token_is_single_use_and_expires() {
        let tmp = TempDir::new().unwrap();
        let store = DeviceAuthStore::load_or_create(tmp.path()).unwrap();
        let t0 = Utc::now();

        // Single-use check
        let issued = store.create_pairing_token(t0, Some("Daniel's iPhone"), 120);
        let (device_token, summary) = store
            .exchange_pairing_token(&issued.raw_token, None, t0 + Duration::seconds(10))
            .unwrap();
        assert_eq!(summary.label, "Daniel's iPhone");
        assert!(!device_token.is_empty());

        // Second exchange with same token must fail immediately
        let reuse = store.exchange_pairing_token(
            &issued.raw_token,
            Some("Second Attempt"),
            t0 + Duration::seconds(11),
        );
        assert_eq!(reuse.unwrap_err(), PairingError::InvalidOrExpired);

        // Expiry check
        let expiring = store.create_pairing_token(t0, None, 60);
        let expired =
            store.exchange_pairing_token(&expiring.raw_token, None, t0 + Duration::seconds(60));
        assert_eq!(expired.unwrap_err(), PairingError::InvalidOrExpired);
    }

    #[test]
    fn device_token_is_stored_hashed_persists_and_revokes_immediately() {
        let tmp = TempDir::new().unwrap();
        let store = DeviceAuthStore::load_or_create(tmp.path()).unwrap();
        let t0 = Utc::now();

        let issued = store.create_pairing_token(t0, None, 120);
        let (device_token, summary) = store
            .exchange_pairing_token(&issued.raw_token, Some("iPhone 16"), t0)
            .unwrap();

        // Raw token must NOT appear on disk; only its SHA-256 hash should be persisted.
        let disk_json = fs::read_to_string(tmp.path().join(DEVICES_FILE_NAME)).unwrap();
        assert!(!disk_json.contains(&device_token));
        assert!(disk_json.contains(&hash_token(&device_token)));

        // Reload from disk and verify authentication updates last_seen_at
        let reloaded = DeviceAuthStore::load_or_create(tmp.path()).unwrap();
        let t1 = t0 + Duration::seconds(45);
        let authed = reloaded.authenticate(&device_token, t1).unwrap();
        assert_eq!(authed.id, summary.id);
        assert_eq!(authed.last_seen_at, t1);

        // Revoke immediately invalidates token
        assert!(reloaded.revoke_device(summary.id, t1).unwrap());
        assert!(reloaded.authenticate(&device_token, t1).is_none());
        assert!(reloaded.list_active_devices().is_empty());
    }

    #[test]
    fn loopback_detection_enforces_peer_ip_host_and_proxy_headers() {
        let local_req = Request::builder()
            .uri("/admin")
            .header(header::HOST, "localhost:8000")
            .extension(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 55555))))
            .body(Body::empty())
            .unwrap();
        assert!(is_loopback_request(&local_req));

        let lan_ip_spoofing_host = Request::builder()
            .uri("/admin")
            .header(header::HOST, "localhost:8000")
            .extension(ConnectInfo(SocketAddr::from(([192, 168, 1, 20], 55555))))
            .body(Body::empty())
            .unwrap();
        assert!(!is_loopback_request(&lan_ip_spoofing_host));

        let lan_hostname_on_loopback = Request::builder()
            .uri("/admin")
            .header(header::HOST, "nightly-journal.local:8000")
            .extension(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 55555))))
            .body(Body::empty())
            .unwrap();
        assert!(!is_loopback_request(&lan_hostname_on_loopback));

        let proxied = Request::builder()
            .uri("/admin")
            .header(header::HOST, "localhost:8000")
            .header("x-forwarded-for", "203.0.113.5")
            .extension(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 55555))))
            .body(Body::empty())
            .unwrap();
        assert!(!is_loopback_request(&proxied));
    }
}
