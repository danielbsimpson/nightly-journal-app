//! Opt-in, non-recoverable passphrase encryption at rest with RAM-only unlock (ADR-0005).
//!
//! - Uses Argon2id to derive a 256-bit key strictly in laptop RAM (`Zeroizing<[u8; 32]>`).
//! - Uses XChaCha20-Poly1305 authenticated encryption with a random 24-byte nonce per file.
//! - Persists only non-secret KDF parameters, an AEAD verifier sentinel, and idle-lock
//!   configuration in `<journals_dir>/.encryption.json` — never a passphrase, key, or
//!   recovery secret.
//! - Atomically migrates plaintext `YYYY-MM-DD_<slug>_<short-id>.json` Entries to slug-free
//!   `YYYY-MM-DD_<short-id>.enc` files so Titles are never leaked in directory listings.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::RwLock;

use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit, OsRng, Payload, rand_core::RngCore};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::models::{Entry, WeeklyReview};

/// Persisted vault metadata filename inside `journals_dir`.
pub const ENCRYPTION_CONFIG_FILENAME: &str = ".encryption.json";

/// Default idle auto-lock timeout in seconds (15 minutes).
pub const DEFAULT_IDLE_LOCK_SECS: u64 = 900;

/// Minimum passphrase length when opting in to encryption.
pub const MIN_PASSPHRASE_CHARS: usize = 8;

/// Binary magic prefix for encrypted Nightly Journal files.
pub const ENCRYPTED_MAGIC: &[u8; 6] = b"NJENC1";

/// XChaCha20-Poly1305 nonce length in bytes.
const NONCE_LEN: usize = 24;

/// Associated data domains so ciphertexts cannot be transplanted across record types.
pub const ENTRY_AAD: &[u8] = b"nightly-journal-entry-v1";
pub const WEEKLY_REVIEW_AAD: &[u8] = b"nightly-journal-weekly-review-v1";
const VERIFIER_AAD: &[u8] = b"nightly-journal-vault-verifier-v1";
const VERIFIER_PLAINTEXT: &[u8] = b"nightly-journal-vault-v1";

/// OWASP-recommended Argon2id baseline parameters (19 MiB, 2 iterations, 1 lane).
const DEFAULT_ARGON2_M_COST_KIB: u32 = 19_456;
const DEFAULT_ARGON2_T_COST: u32 = 2;
const DEFAULT_ARGON2_P_COST: u32 = 1;

/// Derived 256-bit encryption key held strictly in RAM and zeroized on drop.
#[derive(Clone)]
pub struct VaultKey {
    bytes: Zeroizing<[u8; 32]>,
}

impl std::fmt::Debug for VaultKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("VaultKey([REDACTED])")
    }
}

impl VaultKey {
    fn from_bytes(raw: [u8; 32]) -> Self {
        Self {
            bytes: Zeroizing::new(raw),
        }
    }

    /// Encrypt `plaintext` with XChaCha20-Poly1305 and a fresh random 24-byte nonce.
    pub fn encrypt_bytes(&self, plaintext: &[u8], aad: &[u8]) -> Result<Vec<u8>, VaultError> {
        let cipher = XChaCha20Poly1305::new((&*self.bytes).into());
        let mut nonce_bytes = [0u8; NONCE_LEN];
        OsRng.fill_bytes(&mut nonce_bytes);
        let nonce = XNonce::from_slice(&nonce_bytes);

        let ciphertext = cipher
            .encrypt(
                nonce,
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .map_err(|_| VaultError::Crypto("Encryption failed.".to_string()))?;

        let mut out = Vec::with_capacity(ENCRYPTED_MAGIC.len() + NONCE_LEN + ciphertext.len());
        out.extend_from_slice(ENCRYPTED_MAGIC);
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(&ciphertext);
        Ok(out)
    }

    /// Decrypt and authenticate ciphertext produced by [`Self::encrypt_bytes`].
    pub fn decrypt_bytes(&self, blob: &[u8], aad: &[u8]) -> Result<Vec<u8>, VaultError> {
        let header_len = ENCRYPTED_MAGIC.len() + NONCE_LEN;
        if blob.len() <= header_len || &blob[..ENCRYPTED_MAGIC.len()] != ENCRYPTED_MAGIC {
            return Err(VaultError::Crypto("Invalid encrypted file header.".to_string()));
        }
        let nonce = XNonce::from_slice(&blob[ENCRYPTED_MAGIC.len()..header_len]);
        let ciphertext = &blob[header_len..];
        let cipher = XChaCha20Poly1305::new((&*self.bytes).into());

        cipher
            .decrypt(
                nonce,
                Payload {
                    msg: ciphertext,
                    aad,
                },
            )
            .map_err(|_| VaultError::Crypto("Decryption or authentication failed.".to_string()))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct KdfParams {
    algorithm: String,
    salt_b64: String,
    m_cost_kib: u32,
    t_cost: u32,
    p_cost: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedEncryptionConfig {
    version: u32,
    kdf: KdfParams,
    cipher: String,
    verifier_b64: String,
    idle_lock_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VaultStatus {
    pub enabled: bool,
    pub locked: bool,
    pub idle_lock_secs: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kdf: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cipher: Option<String>,
}

#[derive(Debug)]
pub enum VaultError {
    Locked,
    AutoLocked,
    NotEnabled,
    AlreadyEnabled,
    InvalidPassphrase,
    WeakPassphrase(String),
    InvalidSetting(String),
    Crypto(String),
    Io(io::Error),
}

impl std::fmt::Display for VaultError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Locked => write!(f, "Journal is locked."),
            Self::AutoLocked => write!(f, "Journal auto-locked due to inactivity."),
            Self::NotEnabled => write!(f, "Encryption is not enabled for this journal."),
            Self::AlreadyEnabled => write!(f, "Encryption is already enabled for this journal."),
            Self::InvalidPassphrase => write!(f, "Incorrect passphrase."),
            Self::WeakPassphrase(msg) | Self::InvalidSetting(msg) | Self::Crypto(msg) => {
                write!(f, "{msg}")
            }
            Self::Io(err) => write!(f, "{err}"),
        }
    }
}

impl From<io::Error> for VaultError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

struct VaultInner {
    config: Option<PersistedEncryptionConfig>,
    key: Option<VaultKey>,
    last_activity: Option<DateTime<Utc>>,
}

/// Thread-safe manager for opt-in journal encryption and RAM-only key lifecycle.
pub struct JournalVault {
    journals_dir: PathBuf,
    default_idle_lock_secs: u64,
    inner: RwLock<VaultInner>,
}

impl JournalVault {
    /// Load `.encryption.json` if present. When encryption is enabled, the vault
    /// ALWAYS starts locked with no key material in RAM.
    pub fn load(journals_dir: &Path, default_idle_lock_secs: u64) -> io::Result<Self> {
        let config_path = journals_dir.join(ENCRYPTION_CONFIG_FILENAME);
        let config = if config_path.is_file() {
            let raw = fs::read_to_string(&config_path)?;
            let parsed: PersistedEncryptionConfig = serde_json::from_str(&raw).map_err(|err| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Failed to parse {}: {err}", config_path.display()),
                )
            })?;
            Some(parsed)
        } else {
            None
        };

        Ok(Self {
            journals_dir: journals_dir.to_path_buf(),
            default_idle_lock_secs: default_idle_lock_secs.max(1),
            inner: RwLock::new(VaultInner {
                config,
                key: None,
                last_activity: None,
            }),
        })
    }

    /// Return `true` if opt-in encryption is enabled for this journal.
    pub fn is_enabled(&self) -> bool {
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        guard.config.is_some()
    }

    /// Check whether the idle auto-lock window has elapsed; if so, immediately
    /// zeroize the in-memory key and return `true`.
    pub fn check_idle_lock(&self, now: DateTime<Utc>) -> bool {
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let Some(ref cfg) = guard.config else {
            return false;
        };
        if guard.key.is_none() {
            return false;
        }
        let Some(last) = guard.last_activity else {
            return false;
        };
        let timeout = Duration::seconds(cfg.idle_lock_secs.max(1) as i64);
        if now >= last + timeout {
            guard.key = None;
            guard.last_activity = None;
            return true;
        }
        false
    }

    /// Return current vault status (applying idle auto-lock if elapsed).
    pub fn status(&self, now: DateTime<Utc>) -> (VaultStatus, bool) {
        let auto_locked = self.check_idle_lock(now);
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        let status = match &guard.config {
            Some(cfg) => VaultStatus {
                enabled: true,
                locked: guard.key.is_none(),
                idle_lock_secs: cfg.idle_lock_secs,
                kdf: Some(cfg.kdf.algorithm.clone()),
                cipher: Some(cfg.cipher.clone()),
            },
            None => VaultStatus {
                enabled: false,
                locked: false,
                idle_lock_secs: self.default_idle_lock_secs,
                kdf: None,
                cipher: None,
            },
        };
        (status, auto_locked)
    }

    /// Obtain the active encryption key for a journal operation.
    ///
    /// - Returns `Ok(None)` in plaintext mode.
    /// - Returns `Ok(Some(key))` when encrypted and unlocked (refreshing `last_activity`).
    /// - Returns `Err(VaultError::AutoLocked)` if idle timeout just expired.
    /// - Returns `Err(VaultError::Locked)` if already locked.
    pub fn active_key(&self, now: DateTime<Utc>) -> Result<Option<VaultKey>, VaultError> {
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let Some(ref cfg) = guard.config else {
            return Ok(None);
        };
        if guard.key.is_none() {
            return Err(VaultError::Locked);
        }
        if let Some(last) = guard.last_activity {
            let timeout = Duration::seconds(cfg.idle_lock_secs.max(1) as i64);
            if now >= last + timeout {
                guard.key = None;
                guard.last_activity = None;
                return Err(VaultError::AutoLocked);
            }
        }
        guard.last_activity = Some(now);
        Ok(guard.key.clone())
    }

    /// Derive the key in RAM from `passphrase`, verify it against the stored sentinel,
    /// and unlock the journal.
    pub fn unlock(&self, passphrase: &str, now: DateTime<Utc>) -> Result<VaultKey, VaultError> {
        let cfg = {
            let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
            guard.config.clone().ok_or(VaultError::NotEnabled)?
        };

        let candidate = derive_key(passphrase, &cfg.kdf)?;
        let verifier_blob = base64::engine::general_purpose::STANDARD
            .decode(&cfg.verifier_b64)
            .map_err(|_| VaultError::Crypto("Corrupted vault verifier.".to_string()))?;

        let decrypted = candidate
            .decrypt_bytes(&verifier_blob, VERIFIER_AAD)
            .map_err(|_| VaultError::InvalidPassphrase)?;

        if decrypted.as_slice() != VERIFIER_PLAINTEXT {
            return Err(VaultError::InvalidPassphrase);
        }

        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        guard.key = Some(candidate.clone());
        guard.last_activity = Some(now);
        Ok(candidate)
    }

    /// Immediately zeroize the in-memory key and lock the journal.
    pub fn lock(&self) -> bool {
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        guard.key = None;
        guard.last_activity = None;
        guard.config.is_some()
    }

    /// Update the idle auto-lock timeout (in seconds) and persist it when encryption is enabled.
    pub fn set_idle_lock_secs(
        &self,
        idle_lock_secs: u64,
        now: DateTime<Utc>,
    ) -> Result<VaultStatus, VaultError> {
        if idle_lock_secs == 0 {
            return Err(VaultError::InvalidSetting(
                "idle_lock_secs must be at least 1 second.".to_string(),
            ));
        }

        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let (kdf_alg, cipher_alg) = {
            let Some(ref mut cfg) = guard.config else {
                return Err(VaultError::NotEnabled);
            };
            cfg.idle_lock_secs = idle_lock_secs;
            let config_path = self.journals_dir.join(ENCRYPTION_CONFIG_FILENAME);
            persist_config_atomically(&config_path, cfg)?;
            (cfg.kdf.algorithm.clone(), cfg.cipher.clone())
        };
        if guard.key.is_some() {
            guard.last_activity = Some(now);
        }
        Ok(VaultStatus {
            enabled: true,
            locked: guard.key.is_none(),
            idle_lock_secs,
            kdf: Some(kdf_alg),
            cipher: Some(cipher_alg),
        })
    }

    /// Opt in to non-recoverable passphrase encryption and atomically migrate all
    /// plaintext Entries (plus `.trash` and `.weekly-reviews`) to slug-free `.enc` files.
    pub fn enable_and_migrate(
        &self,
        passphrase: &str,
        idle_lock_secs: Option<u64>,
        now: DateTime<Utc>,
    ) -> Result<(VaultKey, usize), VaultError> {
        validate_new_passphrase(passphrase)?;

        let effective_idle_secs = match idle_lock_secs {
            Some(0) => {
                return Err(VaultError::InvalidSetting(
                    "idle_lock_secs must be at least 1 second.".to_string(),
                ));
            }
            Some(secs) => secs,
            None => self.default_idle_lock_secs,
        };

        // Hold write lock across the migration so concurrent reads/writes cannot race.
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        if guard.config.is_some() {
            return Err(VaultError::AlreadyEnabled);
        }

        let mut salt = [0u8; 16];
        OsRng.fill_bytes(&mut salt);
        let kdf = KdfParams {
            algorithm: "argon2id".to_string(),
            salt_b64: base64::engine::general_purpose::STANDARD.encode(salt),
            m_cost_kib: DEFAULT_ARGON2_M_COST_KIB,
            t_cost: DEFAULT_ARGON2_T_COST,
            p_cost: DEFAULT_ARGON2_P_COST,
        };
        let key = derive_key(passphrase, &kdf)?;
        let verifier_blob = key.encrypt_bytes(VERIFIER_PLAINTEXT, VERIFIER_AAD)?;
        let config = PersistedEncryptionConfig {
            version: 1,
            kdf,
            cipher: "xchacha20poly1305".to_string(),
            verifier_b64: base64::engine::general_purpose::STANDARD.encode(verifier_blob),
            idle_lock_secs: effective_idle_secs,
        };

        // Stage all encrypted files into temporary paths before committing `.encryption.json`.
        let mut staged: Vec<(PathBuf, PathBuf, PathBuf)> = Vec::new(); // (tmp, final, original_plain)
        let mut migrated_entries = 0usize;

        let stage_result = (|| -> Result<(), VaultError> {
            // 1. Active plaintext Entry JSON files in journals_dir
            for plain_path in sorted_json_files(&self.journals_dir) {
                let raw = fs::read_to_string(&plain_path)?;
                let entry: Entry = serde_json::from_str(&raw).map_err(|err| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("Could not parse Entry {}: {err}", plain_path.display()),
                    )
                })?;
                let target_name = encrypted_entry_filename(&entry);
                let final_path = self.journals_dir.join(target_name);
                let tmp_path = stage_encrypted_bytes(
                    &self.journals_dir,
                    raw.as_bytes(),
                    ENTRY_AAD,
                    &key,
                )?;
                staged.push((tmp_path, final_path, plain_path));
                migrated_entries += 1;
            }

            // 2. Trashed plaintext Entry JSON files in journals_dir/.trash
            let trash_dir = self.journals_dir.join(".trash");
            if trash_dir.is_dir() {
                for plain_path in sorted_json_files(&trash_dir) {
                    let raw = fs::read_to_string(&plain_path)?;
                    let target_name = if let Ok(entry) = serde_json::from_str::<Entry>(&raw) {
                        encrypted_entry_filename(&entry)
                    } else {
                        let stem = plain_path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("entry");
                        format!("{stem}.enc")
                    };
                    let final_path = unique_destination(&trash_dir, &target_name);
                    let tmp_path =
                        stage_encrypted_bytes(&trash_dir, raw.as_bytes(), ENTRY_AAD, &key)?;
                    staged.push((tmp_path, final_path, plain_path));
                }
            }

            // 3. Weekly Reviews JSON files in journals_dir/.weekly-reviews (excluding state.json)
            let reviews_dir = self.journals_dir.join(".weekly-reviews");
            if reviews_dir.is_dir() {
                for plain_path in sorted_json_files(&reviews_dir) {
                    if plain_path.file_name().and_then(|n| n.to_str()) == Some("state.json") {
                        continue;
                    }
                    let raw = fs::read_to_string(&plain_path)?;
                    let target_name = if let Ok(review) = serde_json::from_str::<WeeklyReview>(&raw)
                    {
                        format!("{}.enc", review.week_start.format("%Y-%m-%d"))
                    } else {
                        let stem = plain_path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("review");
                        format!("{stem}.enc")
                    };
                    let final_path = reviews_dir.join(target_name);
                    let tmp_path = stage_encrypted_bytes(
                        &reviews_dir,
                        raw.as_bytes(),
                        WEEKLY_REVIEW_AAD,
                        &key,
                    )?;
                    staged.push((tmp_path, final_path, plain_path));
                }

                let reviews_trash = reviews_dir.join(".trash");
                if reviews_trash.is_dir() {
                    for plain_path in sorted_json_files(&reviews_trash) {
                        let raw = fs::read_to_string(&plain_path)?;
                        let stem = plain_path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("review");
                        let final_path = unique_destination(&reviews_trash, &format!("{stem}.enc"));
                        let tmp_path = stage_encrypted_bytes(
                            &reviews_trash,
                            raw.as_bytes(),
                            WEEKLY_REVIEW_AAD,
                            &key,
                        )?;
                        staged.push((tmp_path, final_path, plain_path));
                    }
                }
            }

            Ok(())
        })();

        if let Err(err) = stage_result {
            for (tmp_path, _, _) in &staged {
                let _ = fs::remove_file(tmp_path);
            }
            return Err(err);
        }

        // 4. Atomically rename staged `.enc.tmp` files into their final `.enc` paths BEFORE
        //    committing `.encryption.json`. On any rename failure, remove all created `.enc`
        //    and remaining `.enc.tmp` files so plaintext remains completely intact.
        let mut renamed: Vec<PathBuf> = Vec::with_capacity(staged.len());
        let mut plaintext_to_remove: Vec<PathBuf> = Vec::with_capacity(staged.len());
        let mut rename_err: Option<io::Error> = None;
        for (tmp_path, final_path, plain_path) in staged {
            if rename_err.is_some() {
                let _ = fs::remove_file(&tmp_path);
                continue;
            }
            match fs::rename(&tmp_path, &final_path) {
                Ok(()) => {
                    renamed.push(final_path);
                    plaintext_to_remove.push(plain_path);
                }
                Err(err) => {
                    let _ = fs::remove_file(&tmp_path);
                    rename_err = Some(err);
                }
            }
        }
        if let Some(err) = rename_err {
            for created in &renamed {
                let _ = fs::remove_file(created);
            }
            return Err(VaultError::Io(err));
        }

        // 5. Commit `.encryption.json` atomically once all `.enc` files are durably in place.
        let config_path = self.journals_dir.join(ENCRYPTION_CONFIG_FILENAME);
        if let Err(err) = persist_config_atomically(&config_path, &config) {
            for created in &renamed {
                let _ = fs::remove_file(created);
            }
            return Err(VaultError::Io(err));
        }

        // 6. Remove all migrated plaintext files (propagating errors instead of ignoring them).
        for plain_path in plaintext_to_remove {
            fs::remove_file(&plain_path)?;
        }

        guard.config = Some(config);
        guard.key = Some(key.clone());
        guard.last_activity = Some(now);

        Ok((key, migrated_entries))
    }
}

/// Build the slug-free encrypted Entry filename `YYYY-MM-DD_<short-id>.enc` (ADR-0001, ADR-0005).
pub fn encrypted_entry_filename(entry: &Entry) -> String {
    let short_id = &entry.id.to_string()[..8];
    format!("{}_{}.enc", entry.created_at.format("%Y-%m-%d"), short_id)
}

fn validate_new_passphrase(passphrase: &str) -> Result<(), VaultError> {
    if passphrase.chars().count() < MIN_PASSPHRASE_CHARS {
        return Err(VaultError::WeakPassphrase(format!(
            "Passphrase must be at least {MIN_PASSPHRASE_CHARS} characters."
        )));
    }
    Ok(())
}

fn derive_key(passphrase: &str, kdf: &KdfParams) -> Result<VaultKey, VaultError> {
    if kdf.algorithm != "argon2id" {
        return Err(VaultError::Crypto(format!(
            "Unsupported KDF algorithm: {}",
            kdf.algorithm
        )));
    }
    let salt = base64::engine::general_purpose::STANDARD
        .decode(&kdf.salt_b64)
        .map_err(|_| VaultError::Crypto("Invalid KDF salt encoding.".to_string()))?;
    let params = Params::new(kdf.m_cost_kib, kdf.t_cost, kdf.p_cost, Some(32))
        .map_err(|err| VaultError::Crypto(format!("Invalid Argon2id parameters: {err}")))?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);

    let mut raw_key = [0u8; 32];
    argon2
        .hash_password_into(passphrase.as_bytes(), &salt, &mut raw_key)
        .map_err(|err| VaultError::Crypto(format!("Key derivation failed: {err}")))?;
    Ok(VaultKey::from_bytes(raw_key))
}

fn stage_encrypted_bytes(
    dir: &Path,
    plaintext: &[u8],
    aad: &[u8],
    key: &VaultKey,
) -> Result<PathBuf, VaultError> {
    let encrypted = key.encrypt_bytes(plaintext, aad)?;
    let tmp_path = dir.join(format!(".migrate-{}.enc.tmp", Uuid::new_v4().simple()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)?;
    file.write_all(&encrypted)?;
    file.sync_all()?;
    Ok(tmp_path)
}

fn persist_config_atomically(path: &Path, config: &PersistedEncryptionConfig) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut json = serde_json::to_string_pretty(config)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    json.push('\n');

    let tmp_path = path.with_extension(format!("json.{}.tmp", Uuid::new_v4().simple()));
    let write_res = (|| -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(json.as_bytes())?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

fn sorted_json_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = read_dir
        .filter_map(|res| res.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path.extension().and_then(|ext| ext.to_str()) == Some("json")
                && path.file_name().and_then(|n| n.to_str()) != Some(ENCRYPTION_CONFIG_FILENAME)
        })
        .collect();
    paths.sort();
    paths
}

fn unique_destination(dir: &Path, filename: &str) -> PathBuf {
    let candidate = dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }
    let path = Path::new(filename);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("enc");
    let mut counter = 1u32;
    loop {
        let numbered = dir.join(format!("{stem}_{counter}.{ext}"));
        if !numbered.exists() {
            return numbered;
        }
        counter += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::save_entry;
    use crate::models::{Entry, Mood};
    use tempfile::TempDir;

    fn sample_entry(title: &str) -> Entry {
        Entry {
            id: Uuid::new_v4(),
            created_at: Utc::now(),
            edited_at: None,
            title: title.to_string(),
            summary: "Private reflection summary.".to_string(),
            mood: Mood::Reflective,
            tags: vec!["private".into(), "evening".into(), "calm".into()],
            action_items: vec!["Rest well".into()],
            raw_transcript: "Secret verbatim transcript content.".to_string(),
            audio_duration_seconds: 12.5,
            prompt: None,
        }
    }

    #[test]
    fn opt_in_migration_creates_slug_free_enc_files_with_no_leftover_plaintext_or_key_on_disk() {
        let dir = TempDir::new().unwrap();
        let entry = sample_entry("Ultra Secret Title");
        save_entry(&entry, dir.path()).unwrap();

        let vault = JournalVault::load(dir.path(), 600).unwrap();
        assert!(!vault.is_enabled());

        let t0 = Utc::now();
        let passphrase = "correct-horse-battery-staple";
        let (key, count) = vault.enable_and_migrate(passphrase, Some(120), t0).unwrap();
        assert_eq!(count, 1);
        assert!(vault.is_enabled());

        // No plaintext Entry .json files left in journals_dir
        let json_files = sorted_json_files(dir.path());
        assert!(json_files.is_empty(), "Expected no leftover plaintext .json files");

        // Slug-free YYYY-MM-DD_<short-id>.enc exists and does not leak Title
        let enc_name = encrypted_entry_filename(&entry);
        assert!(!enc_name.to_lowercase().contains("secret"));
        let enc_path = dir.path().join(&enc_name);
        assert!(enc_path.is_file());

        // Ciphertext on disk must not contain plaintext title or transcript
        let raw_enc = fs::read(&enc_path).unwrap();
        let raw_enc_lossy = String::from_utf8_lossy(&raw_enc);
        assert!(!raw_enc_lossy.contains("Ultra Secret Title"));
        assert!(!raw_enc_lossy.contains("Secret verbatim transcript"));

        // .encryption.json must not contain the passphrase
        let config_text = fs::read_to_string(dir.path().join(ENCRYPTION_CONFIG_FILENAME)).unwrap();
        assert!(!config_text.contains(passphrase));

        // Decryption roundtrip succeeds with derived key
        let plain = key.decrypt_bytes(&raw_enc, ENTRY_AAD).unwrap();
        let decoded: Entry = serde_json::from_slice(&plain).unwrap();
        assert_eq!(decoded.id, entry.id);
        assert_eq!(decoded.title, "Ultra Secret Title");

        // Fresh reload starts locked, rejects wrong passphrase, unlocks with right passphrase
        let reloaded = JournalVault::load(dir.path(), 600).unwrap();
        let (status, _) = reloaded.status(t0);
        assert!(status.enabled);
        assert!(status.locked);
        assert!(matches!(
            reloaded.active_key(t0),
            Err(VaultError::Locked)
        ));
        assert!(matches!(
            reloaded.unlock("wrong-passphrase", t0),
            Err(VaultError::InvalidPassphrase)
        ));
        let unlocked_key = reloaded.unlock(passphrase, t0).unwrap();
        assert!(reloaded.active_key(t0 + Duration::seconds(60)).is_ok());

        // Idle auto-lock triggers after configured 120s
        assert!(matches!(
            reloaded.active_key(t0 + Duration::seconds(180)),
            Err(VaultError::AutoLocked)
        ));
        assert!(matches!(
            reloaded.active_key(t0 + Duration::seconds(181)),
            Err(VaultError::Locked)
        ));

        // Explicit lock works immediately
        reloaded.unlock(passphrase, t0 + Duration::seconds(200)).unwrap();
        reloaded.lock();
        assert!(matches!(
            reloaded.active_key(t0 + Duration::seconds(201)),
            Err(VaultError::Locked)
        ));
        drop(unlocked_key);
    }
}
