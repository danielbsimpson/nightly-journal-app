//! Read-only planning and no-overwrite publication of version 2 exports.
use crate::{
    errors::{ApiError, FieldError},
    export::EXPORT_SCHEMA_VERSION,
    journal,
    models::{Entry, EntryDetail, WeeklyReview},
    vault::{ENCRYPTION_CONFIG_FILENAME, VaultKey},
    weekly_reviews as reviews,
};
use chrono::{DateTime, Datelike, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    mode: Mode,
    backup: Backup,
    confirm: Option<String>,
}

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Mode {
    Restore,
    Merge,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Backup {
    schema_version: u32,
    exported_at: DateTime<Utc>,
    entry_count: usize,
    entries: Vec<EntryDetail>,
    weekly_review_count: usize,
    weekly_reviews: Vec<WeeklyReview>,
}

#[derive(Default, Serialize)]
struct Counts {
    new: usize,
    identical: usize,
    conflicting: usize,
}

#[derive(Default, Serialize)]
pub struct Report {
    entries: Counts,
    weekly_reviews: Counts,
    notes: Vec<String>,
    token: String,
    pub applied: usize,
    skipped: usize,
}

fn invalid(message: &str) -> ApiError {
    ApiError::validation(vec![FieldError::new("backup", message)])
}

impl Backup {
    fn validate(&mut self) -> Result<(), ApiError> {
        if self.schema_version != EXPORT_SCHEMA_VERSION
            || self.entry_count != self.entries.len()
            || self.weekly_review_count != self.weekly_reviews.len()
        {
            return Err(invalid(
                "Select a complete version 2 JSON export with matching record counts.",
            ));
        }
        let mut ids = HashSet::new();
        let mut weeks = HashSet::new();
        for item in &mut self.entries {
            let e = &item.entry;
            if e.id.is_nil()
                || !ids.insert(e.id)
                || !(1..=9999).contains(&e.created_at.year())
                || e.edited_at.is_some_and(|t| t < e.created_at)
                || item.valence != e.mood.valence()
            {
                return Err(invalid("Invalid Entry identity, timestamp or Valence."));
            }
            item.entry = e
                .clone()
                .validate_and_normalize()
                .map_err(ApiError::validation)?;
        }
        let review_ids: HashSet<_> = self.weekly_reviews.iter().map(|r| r.id).collect();
        for r in &mut self.weekly_reviews {
            let mut sources = HashSet::new();
            if r.id.is_nil()
                || !ids.insert(r.id)
                || !weeks.insert(r.week_start)
                || !(1..=9999).contains(&r.week_start.year())
                || r.source_entry_ids
                    .iter()
                    .any(|id| id.is_nil() || review_ids.contains(id) || !sources.insert(id))
                || r.source_fingerprint.len() != 64
                || !r.source_fingerprint.bytes().all(|c| c.is_ascii_hexdigit())
            {
                return Err(invalid(
                    "Invalid Weekly Review identity, week or source references.",
                ));
            }
            *r = r
                .clone()
                .validate_and_normalize()
                .map_err(ApiError::validation)?;
        }
        Ok(())
    }
}

// Normal browsing skips corrupt records. An import must fail closed instead.
fn records<T>(
    dir: &Path,
    ignore: &str,
    key: Option<&VaultKey>,
    read: fn(&Path, Option<&VaultKey>) -> Option<T>,
) -> io::Result<Vec<T>> {
    let mut result = Vec::new();
    if !dir.try_exists()? {
        return Ok(result);
    }
    let mut paths = fs::read_dir(dir)?
        .map(|item| item.map(|f| f.path()))
        .collect::<io::Result<Vec<_>>>()?;
    paths.sort();
    for path in paths {
        if path.file_name().is_some_and(|name| name == ignore) {
            continue;
        }
        if let Some(ext @ ("json" | "enc")) = path.extension().and_then(|s| s.to_str()) {
            if (ext == "enc") != key.is_some() {
                return Err(io::ErrorKind::InvalidData.into());
            }
            result.push(read(&path, key).ok_or(io::ErrorKind::InvalidData)?);
        }
    }
    Ok(result)
}

pub fn import(
    mut request: Request,
    dir: &Path,
    key: Option<&VaultKey>,
    boundary: u32,
    now: DateTime<Utc>,
) -> Result<Report, ApiError> {
    request.backup.validate()?;
    let read_error = |_| {
        ApiError::conflict(
            "UNREADABLE_DESTINATION",
            "Check unreadable records in the destination before importing.",
        )
    };
    let entries = records(
        dir,
        ENCRYPTION_CONFIG_FILENAME,
        key,
        journal::read_entry_file,
    )
    .map_err(read_error)?;
    let saved = records(
        &reviews::weekly_reviews_dir(dir),
        "state.json",
        key,
        reviews::read_review_file,
    )
    .map_err(read_error)?;
    let trash = records(
        &dir.join(".trash"),
        ENCRYPTION_CONFIG_FILENAME,
        key,
        journal::read_entry_file,
    )
    .map_err(read_error)?;
    if request.mode == Mode::Restore
        && (!entries.is_empty() || !saved.is_empty() || !trash.is_empty())
    {
        return Err(ApiError::conflict(
            "NOT_EMPTY",
            "Restore requires an empty journal. Choose Merge to keep existing records.",
        ));
    }
    let mut report = Report::default();
    let mut incoming = Vec::new();
    let mut interpretations = Vec::new();
    let active: HashMap<_, _> = entries.iter().map(|e| (e.id, e)).collect();
    let deleted: HashSet<_> = trash.iter().map(|e| e.id).collect();
    let mut conflicts = HashSet::new();
    for item in &request.backup.entries {
        let entry = &item.entry;
        if active.get(&entry.id) == Some(&entry) {
            report.entries.identical += 1;
        } else if active.contains_key(&entry.id)
            || deleted.contains(&entry.id)
            || saved.iter().any(|r| r.id == entry.id)
        {
            conflicts.insert(entry.id);
            report.entries.conflicting += 1;
            report.notes.push(format!(
                "Skip Entry {}. Its ID is already in use or in Trash.",
                entry.id
            ));
        } else {
            incoming.push(entry);
        }
    }
    let mut combined = entries.clone();
    combined.extend(incoming.iter().copied().cloned());
    let by_week = reviews::group_entries_by_week(&combined, boundary);
    for current in &saved {
        if !current.outdated
            && incoming.iter().any(|entry| {
                reviews::week_start_for(journal::journal_day_for(entry.created_at, boundary))
                    == current.week_start
            })
        {
            report.notes.push(format!(
                "New Entries will mark the saved Weekly Review for {} outdated.",
                current.week_start
            ));
        }
    }
    let available: HashSet<_> = combined.iter().map(|e| e.id).collect();
    for review in &request.backup.weekly_reviews {
        let week = review.week_start;
        let existing = saved
            .iter()
            .find(|r| r.id == review.id || r.week_start == week);
        let conflict = if let Some(current) = existing {
            // Outdated is a local, sticky status that can change after import.
            let mut comparable = review.clone();
            comparable.outdated = current.outdated;
            comparable.outdated_at = current.outdated_at;
            if &comparable == current {
                report.weekly_reviews.identical += 1;
                continue;
            }
            Some("the ID or week already has another version")
        } else if available.contains(&review.id) || deleted.contains(&review.id) {
            Some("the ID belongs to an Entry")
        } else if review
            .source_entry_ids
            .iter()
            .any(|id| conflicts.contains(id))
        {
            Some("a source Entry conflicts with the destination")
        } else {
            None
        };
        if let Some(reason) = conflict {
            report.weekly_reviews.conflicting += 1;
            report.notes.push(format!(
                "Skip Weekly Review {week} ({}). {reason}.",
                review.id
            ));
            continue;
        }
        let sources = by_week.get(&week).map(Vec::as_slice).unwrap_or_default();
        let mut imported = review.clone();
        if review.outdated
            || review.source_fingerprint != reviews::compute_source_fingerprint(sources)
            || review
                .source_entry_ids
                .iter()
                .any(|id| !sources.iter().any(|(_, e)| e.id == *id))
            || review.source_entry_count != sources.len()
        {
            if !imported.outdated {
                imported.outdated = true;
                imported.outdated_at = Some(now);
            }
            report.notes.push(format!("Import Weekly Review {week} as outdated. Original source IDs are retained, including any unavailable Entries."));
        }
        interpretations.push(imported);
    }
    report.entries.new = incoming.len();
    report.weekly_reviews.new = interpretations.len();
    let digest = Sha256::digest(
        serde_json::to_vec(&(
            &request.mode,
            &request.backup,
            &report,
            boundary,
            key.is_some(),
            &entries,
            &saved,
        ))
        .unwrap(),
    );
    report.token = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, digest);
    if let Some(token) = request.confirm {
        if token != report.token {
            return Err(ApiError::conflict(
                "STALE_PLAN",
                "The import plan changed. Preview the backup again.",
            ));
        }
        let count = incoming.len() + interpretations.len();
        if count > 0 {
            publish(dir, &incoming, &interpretations, key).map_err(|err| {
                tracing::error!("Import failed: {err}");
                ApiError::internal("Import failed. Check available space and journal permissions.")
            })?;
        }
        report.applied = count;
        report.skipped = request.backup.entry_count + request.backup.weekly_review_count - count;
    }
    Ok(report)
}

// Stage with the normal writers so even temporary files respect destination encryption.
// A pending directory is a rollback log: only remove links to our own staged files.
fn staged_files(stage: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for relative in [PathBuf::new(), reviews::weekly_reviews_dir(Path::new(""))] {
        let root = stage.join(&relative);
        if !root.try_exists()? {
            continue;
        }
        for file in fs::read_dir(root)? {
            let file = file?;
            if file.file_type()?.is_file() && file.file_name() != ".transaction" {
                files.push(relative.join(file.file_name()));
            }
        }
    }
    Ok(files)
}

const PENDING: &str = ".journal-import-pending";
const COMPLETE: &str = ".journal-import-complete";

pub fn recover(dir: &Path) -> io::Result<()> {
    let stage = dir.join(PENDING);
    if stage.try_exists()? {
        verify_stage(&stage)?;
        for path in staged_files(&stage)? {
            let target = dir.join(&path);
            if target.try_exists()? && same_file::is_same_file(stage.join(&path), &target)? {
                fs::remove_file(target)?;
            }
        }
        cleanup(&stage)?;
    }
    cleanup_complete(dir)
}

pub fn cleanup_complete(dir: &Path) -> io::Result<()> {
    // Never migrate encryption or start a new import over a failed rollback.
    if dir.join(PENDING).try_exists()? {
        return Err(io::Error::other(
            "Pending import requires restart for recovery",
        ));
    }
    let done = dir.join(COMPLETE);
    if done.try_exists()? {
        verify_stage(&done)?;
        cleanup(&done)?;
    }
    Ok(())
}

// Only remove the marker after all staged data is gone. A crash before the
// first record or after the last unlink can leave just the marker or an empty dir.
fn cleanup(stage: &Path) -> io::Result<()> {
    for child in fs::read_dir(stage)? {
        let child = child?;
        if child.file_name() == ".transaction" {
            continue;
        }
        if child.file_type()?.is_dir() {
            fs::remove_dir_all(child.path())?;
        } else {
            fs::remove_file(child.path())?;
        }
    }
    let marker = stage.join(".transaction");
    if marker.try_exists()? {
        fs::remove_file(marker)?;
    }
    fs::remove_dir(stage)
}

fn verify_stage(stage: &Path) -> io::Result<()> {
    if !stage.symlink_metadata()?.file_type().is_dir() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let marker = stage.join(".transaction");
    if fs::read_dir(stage)?.all(|item| item.is_ok_and(|file| file.file_name() == ".transaction"))
        || fs::read(marker)? == b"journal-v2"
    {
        Ok(())
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}

fn publish(
    dir: &Path,
    entries: &[&Entry],
    reviews: &[WeeklyReview],
    key: Option<&VaultKey>,
) -> io::Result<()> {
    cleanup_complete(dir)?;
    let stage = dir.join(PENDING);
    fs::create_dir(&stage)?;
    if let Err(err) = fs::write(stage.join(".transaction"), b"journal-v2") {
        fs::remove_dir_all(&stage)?;
        return Err(err);
    }
    let result = (|| {
        for e in entries {
            journal::save_entry_with_key(e, &stage, key)?;
        }
        for r in reviews {
            reviews::save_review(&stage, r, key)?;
        }
        if !reviews.is_empty() {
            reviews::initialize_weekly_reviews_directories(dir)?;
        }
        for relative in staged_files(&stage)? {
            fs::hard_link(stage.join(&relative), dir.join(relative))?;
        }
        fs::rename(&stage, dir.join(COMPLETE))
    })();
    if let Err(err) = result {
        recover(dir)?;
        return Err(err);
    }
    if let Err(err) = cleanup_complete(dir) {
        tracing::warn!("Committed import cleanup deferred: {err}");
    }
    Ok(())
}
