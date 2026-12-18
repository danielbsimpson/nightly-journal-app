//! Persistence and Journal Day helpers for individual plaintext JSON Entries.
//!
//! Preserves 100% filename (`YYYY-MM-DD_slug_<short-id>.json`, ADR-0001) and
//! schema compatibility with existing Entries.

use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, Local, NaiveDate, Timelike, Utc};
use tracing::warn;
use uuid::Uuid;

use crate::models::{Entry, ValidatedEntryUpdate};
use crate::vault::{ENCRYPTION_CONFIG_FILENAME, ENTRY_AAD, VaultKey, encrypted_entry_filename};

/// Create `journals_dir` and `journals_dir/.trash` if they do not exist.
pub fn initialize_journal_directories(journals_dir: &Path) -> io::Result<()> {
    fs::create_dir_all(journals_dir)?;
    fs::create_dir_all(journals_dir.join(".trash"))?;
    Ok(())
}

/// Derive the Journal Day for a UTC timestamp in local time (ADR-0002).
pub fn journal_day_for(created_at: DateTime<Utc>, day_boundary_hour: u32) -> NaiveDate {
    let local_dt = created_at.with_timezone(&Local);
    if local_dt.hour() < day_boundary_hour {
        local_dt.date_naive() - Duration::days(1)
    } else {
        local_dt.date_naive()
    }
}

/// Turn an Entry title into a readable lowercase ASCII filename slug (ADR-0001).
pub fn slugify_title(title: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = true;

    for ch in title.to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch);
            prev_dash = false;
        } else if !prev_dash {
            slug.push('-');
            prev_dash = true;
        }
    }

    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        "entry".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Persist a new Entry as `YYYY-MM-DD_<slug>_<short-id>.json` (plaintext mode).
pub fn save_entry(entry: &Entry, journals_dir: &Path) -> io::Result<()> {
    save_entry_with_key(entry, journals_dir, None)
}

/// Persist a new Entry in either plaintext (`YYYY-MM-DD_<slug>_<short-id>.json`) or
/// slug-free encrypted (`YYYY-MM-DD_<short-id>.enc`, ADR-0005) format.
pub fn save_entry_with_key(
    entry: &Entry,
    journals_dir: &Path,
    key: Option<&VaultKey>,
) -> io::Result<()> {
    initialize_journal_directories(journals_dir)?;

    let mut json = serde_json::to_string_pretty(entry)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    json.push('\n');

    let (filename, payload): (String, Vec<u8>) = match key {
        Some(vault_key) => {
            let encrypted = vault_key
                .encrypt_bytes(json.as_bytes(), ENTRY_AAD)
                .map_err(|err| io::Error::other(err.to_string()))?;
            (encrypted_entry_filename(entry), encrypted)
        }
        None => {
            let slug = slugify_title(&entry.title);
            let short_id = &entry.id.to_string()[..8];
            let name = format!(
                "{}_{}_{}.json",
                entry.created_at.format("%Y-%m-%d"),
                slug,
                short_id
            );
            (name, json.into_bytes())
        }
    };

    let path = journals_dir.join(filename);
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(&payload)?;
    file.sync_all()?;
    Ok(())
}

pub(crate) fn read_entry_file(path: &Path, key: Option<&VaultKey>) -> Option<Entry> {
    if !path.is_file() {
        return None;
    }
    let contents = match key {
        Some(vault_key) => {
            let raw_bytes = match fs::read(path) {
                Ok(b) => b,
                Err(err) => {
                    warn!(
                        "Skipping unreadable encrypted Entry file {}: {}",
                        path.display(),
                        err
                    );
                    return None;
                }
            };
            let decrypted = match vault_key.decrypt_bytes(&raw_bytes, ENTRY_AAD) {
                Ok(plain) => plain,
                Err(err) => {
                    warn!(
                        "Skipping undecryptable Entry file {}: {}",
                        path.display(),
                        err
                    );
                    return None;
                }
            };
            match String::from_utf8(decrypted) {
                Ok(text) => text,
                Err(err) => {
                    warn!(
                        "Skipping non-UTF8 decrypted Entry file {}: {}",
                        path.display(),
                        err
                    );
                    return None;
                }
            }
        }
        None => match fs::read_to_string(path) {
            Ok(c) => c,
            Err(err) => {
                warn!("Skipping unreadable Entry file {}: {}", path.display(), err);
                return None;
            }
        },
    };

    match serde_json::from_str::<Entry>(&contents) {
        Ok(entry) => match entry.validate_and_normalize() {
            Ok(valid) => Some(valid),
            Err(errs) => {
                warn!(
                    "Skipping invalid Entry file {}: {} validation error(s)",
                    path.display(),
                    errs.len()
                );
                None
            }
        },
        Err(err) => {
            warn!("Skipping invalid Entry file {}: {}", path.display(), err);
            None
        }
    }
}

fn sorted_entry_files(journals_dir: &Path, encrypted: bool) -> Vec<PathBuf> {
    let Ok(read_dir) = fs::read_dir(journals_dir) else {
        return Vec::new();
    };
    let expected_ext = if encrypted { "enc" } else { "json" };
    let mut paths: Vec<PathBuf> = read_dir
        .filter_map(|res| res.ok())
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path.extension().and_then(|ext| ext.to_str()) == Some(expected_ext)
                && path.file_name().and_then(|n| n.to_str()) != Some(ENCRYPTION_CONFIG_FILENAME)
        })
        .collect();
    paths.sort();
    paths
}

/// Load every valid Entry JSON file from `journals_dir` (ignoring `.trash`).
pub fn load_all_entries(journals_dir: &Path) -> Vec<Entry> {
    load_all_entries_with_key(journals_dir, None)
}

/// Load every valid Entry from `journals_dir` using plaintext or encrypted storage.
pub fn load_all_entries_with_key(journals_dir: &Path, key: Option<&VaultKey>) -> Vec<Entry> {
    if !journals_dir.is_dir() {
        return Vec::new();
    }
    sorted_entry_files(journals_dir, key.is_some())
        .iter()
        .filter_map(|path| read_entry_file(path, key))
        .collect()
}

fn locate_entry(
    entry_id: Uuid,
    journals_dir: &Path,
    key: Option<&VaultKey>,
) -> Option<(PathBuf, Entry)> {
    if !journals_dir.is_dir() {
        return None;
    }

    let ext = if key.is_some() { "enc" } else { "json" };
    let suffix = format!("_{}.{ext}", &entry_id.to_string()[..8]);
    let all_files = sorted_entry_files(journals_dir, key.is_some());
    let mut checked = HashSet::new();

    for path in &all_files {
        let matches_suffix = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(&suffix));
        if matches_suffix {
            checked.insert(path.clone());
            if let Some(entry) = read_entry_file(path, key)
                && entry.id == entry_id
            {
                return Some((path.clone(), entry));
            }
        }
    }

    for path in &all_files {
        if checked.contains(path) {
            continue;
        }
        if let Some(entry) = read_entry_file(path, key)
            && entry.id == entry_id
        {
            return Some((path.clone(), entry));
        }
    }

    None
}

/// Resolve an Entry by UUID (using the 8-char filename suffix fast-path per ADR-0001).
pub fn load_entry(entry_id: Uuid, journals_dir: &Path) -> Option<Entry> {
    load_entry_with_key(entry_id, journals_dir, None)
}

/// Resolve an Entry by UUID in either plaintext or encrypted mode.
pub fn load_entry_with_key(
    entry_id: Uuid,
    journals_dir: &Path,
    key: Option<&VaultKey>,
) -> Option<Entry> {
    locate_entry(entry_id, journals_dir, key).map(|(_, entry)| entry)
}

fn write_entry_atomically(path: &Path, entry: &Entry, key: Option<&VaultKey>) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Entry path has no parent"))?;
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("entry");
    let tmp_name = format!(".{stem}.{}.tmp", Uuid::new_v4().simple());
    let tmp_path = parent.join(tmp_name);

    let mut json = serde_json::to_string_pretty(entry)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    json.push('\n');

    let payload = match key {
        Some(vault_key) => vault_key
            .encrypt_bytes(json.as_bytes(), ENTRY_AAD)
            .map_err(|err| io::Error::other(err.to_string()))?,
        None => json.into_bytes(),
    };

    let write_result = (|| -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(&payload)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

/// Apply editable field updates in place without renaming the Entry file (ADR-0001).
pub fn update_entry(
    entry_id: Uuid,
    updates: ValidatedEntryUpdate,
    journals_dir: &Path,
) -> io::Result<Option<Entry>> {
    update_entry_with_key(entry_id, updates, journals_dir, None)
}

/// Apply editable field updates in place in plaintext or encrypted mode.
pub fn update_entry_with_key(
    entry_id: Uuid,
    updates: ValidatedEntryUpdate,
    journals_dir: &Path,
    key: Option<&VaultKey>,
) -> io::Result<Option<Entry>> {
    let Some((path, mut entry)) = locate_entry(entry_id, journals_dir, key) else {
        return Ok(None);
    };

    if let Some(title) = updates.title {
        entry.title = title;
    }
    if let Some(summary) = updates.summary {
        entry.summary = summary;
    }
    if let Some(mood) = updates.mood {
        entry.mood = mood;
    }
    if let Some(tags) = updates.tags {
        entry.tags = tags;
    }
    if let Some(action_items) = updates.action_items {
        entry.action_items = action_items;
    }
    if entry.edited_at.is_none() {
        entry.edited_at = Some(Utc::now());
    }

    write_entry_atomically(&path, &entry, key)?;
    Ok(Some(entry))
}

pub fn restore_entry(id: Uuid, dir: &Path, key: Option<&VaultKey>) -> io::Result<Option<Entry>> {
    let Some((source, entry)) = locate_entry(id, &dir.join(".trash"), key) else {
        return Ok(None);
    };
    if locate_entry(id, dir, key).is_some() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    // Publish the original bytes without replacing a file, even on Unix.
    let target = dir.join(source.file_name().unwrap());
    fs::hard_link(&source, &target)?;
    if let Err(err) = fs::remove_file(source) {
        fs::remove_file(target)?;
        return Err(err);
    }
    Ok(Some(entry))
}

fn unique_trash_destination(trash_dir: &Path, filename: &str) -> PathBuf {
    let candidate = trash_dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }

    let path = Path::new(filename);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("entry");
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("json");
    let mut counter = 1u32;
    loop {
        let numbered = trash_dir.join(format!("{stem}_{counter}.{ext}"));
        if !numbered.exists() {
            return numbered;
        }
        counter += 1;
    }
}

/// Move an Entry's file into `journals_dir/.trash` without unlinking it.
pub fn delete_entry(entry_id: Uuid, journals_dir: &Path) -> io::Result<Option<PathBuf>> {
    delete_entry_with_key(entry_id, journals_dir, None)
}

/// Move an Entry's plaintext or encrypted file into `journals_dir/.trash`.
pub fn delete_entry_with_key(
    entry_id: Uuid,
    journals_dir: &Path,
    key: Option<&VaultKey>,
) -> io::Result<Option<PathBuf>> {
    let Some((source_path, _)) = locate_entry(entry_id, journals_dir, key) else {
        return Ok(None);
    };

    initialize_journal_directories(journals_dir)?;
    let filename = source_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Invalid Entry filename"))?;
    let destination = unique_trash_destination(&journals_dir.join(".trash"), filename);

    if let Err(rename_err) = fs::rename(&source_path, &destination) {
        // Cross-device fallback
        fs::copy(&source_path, &destination).map_err(|_| rename_err)?;
        fs::remove_file(&source_path)?;
    }

    Ok(Some(destination))
}
