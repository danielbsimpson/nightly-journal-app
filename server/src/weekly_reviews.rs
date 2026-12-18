//! Storage, Monday–Sunday Journal Day boundaries, catch-up, and lifecycle for Weekly Reviews.
//!
//! Weekly Reviews are opt-in model interpretations spanning Monday–Sunday Journal
//! Days (ADR-0002). They are stored in `<journals_dir>/.weekly-reviews/` — strictly
//! separate from `<journals_dir>/*.json` Entries — so they are never indexed as
//! Entries and never count toward a Streak.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc, Weekday};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use tracing::warn;
use uuid::Uuid;

use crate::config::Settings;
use crate::errors::ApiError;
use crate::journal::journal_day_for;
use crate::llm::{ProcessingError, generate_weekly_review};
use crate::models::{
    Entry, WEEKLY_REVIEW_INTERPRETATION_LABEL, WeeklyReview, WeeklyReviewDraft,
    WeeklyReviewSyncResponse,
};
use crate::vault::{VaultKey, WEEKLY_REVIEW_AAD};

const REVIEWS_DIRNAME: &str = ".weekly-reviews";
const STATE_FILENAME: &str = "state.json";

#[derive(Debug)]
pub enum RegenerateError {
    InvalidWeekStart,
    NoSourceEntries,
    Processing(ProcessingError),
    Io(io::Error),
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct PersistedState {
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    deleted_weeks: Vec<String>,
}

/// Return the dedicated directory where Weekly Reviews are stored.
pub fn weekly_reviews_dir(journals_dir: &Path) -> PathBuf {
    journals_dir.join(REVIEWS_DIRNAME)
}

/// Create the Weekly Reviews directory and its recoverable trash folder.
pub fn initialize_weekly_reviews_directories(journals_dir: &Path) -> io::Result<PathBuf> {
    let root = weekly_reviews_dir(journals_dir);
    fs::create_dir_all(&root)?;
    fs::create_dir_all(root.join(".trash"))?;
    Ok(root)
}

/// Return the Monday starting the Monday–Sunday week containing `journal_day`.
pub fn week_start_for(journal_day: NaiveDate) -> NaiveDate {
    let days_from_monday = journal_day.weekday().num_days_from_monday() as i64;
    journal_day - Duration::days(days_from_monday)
}

/// Return the Sunday ending the Monday–Sunday week starting on `week_start`.
pub fn week_end_for(week_start: NaiveDate) -> Result<NaiveDate, &'static str> {
    if week_start.weekday() != Weekday::Mon {
        return Err("week_start must be a Monday.");
    }
    Ok(week_start + Duration::days(6))
}

/// Return `true` when the Sunday Journal Day of `week_start` has fully ended.
pub fn is_week_completed(
    week_start: NaiveDate,
    now: DateTime<Utc>,
    day_boundary_hour: u32,
) -> bool {
    let Ok(week_end) = week_end_for(week_start) else {
        return false;
    };
    let current_day = journal_day_for(now, day_boundary_hour);
    week_end < current_day
}

/// Bucket Entries by Monday–Sunday Journal Day week, ordered chronologically.
pub fn group_entries_by_week(
    entries: &[Entry],
    day_boundary_hour: u32,
) -> BTreeMap<NaiveDate, Vec<(NaiveDate, Entry)>> {
    let mut chronological: Vec<Entry> = entries.to_vec();
    chronological.sort_by(|a, b| {
        a.created_at
            .cmp(&b.created_at)
            .then_with(|| a.id.cmp(&b.id))
    });

    let mut grouped: BTreeMap<NaiveDate, Vec<(NaiveDate, Entry)>> = BTreeMap::new();
    for entry in chronological {
        let day = journal_day_for(entry.created_at, day_boundary_hour);
        let start = week_start_for(day);
        grouped.entry(start).or_default().push((day, entry));
    }
    grouped
}

/// Compute a deterministic SHA-256 hex fingerprint over all source Entries in a week.
pub fn compute_source_fingerprint(week_entries: &[(NaiveDate, Entry)]) -> String {
    let mut ordered: Vec<&(NaiveDate, Entry)> = week_entries.iter().collect();
    ordered.sort_by(|a, b| {
        a.1.created_at
            .cmp(&b.1.created_at)
            .then_with(|| a.1.id.cmp(&b.1.id))
    });

    // Keys are inserted in alphabetical order via serde_json::json! / BTreeMap so
    // serialization is canonical across runs.
    let canonical: Vec<serde_json::Value> = ordered
        .into_iter()
        .map(|(day, entry)| {
            json!({
                "action_items": entry.action_items,
                "created_at": entry.created_at.to_rfc3339(),
                "edited_at": entry.edited_at.map(|dt| dt.to_rfc3339()),
                "id": entry.id.to_string(),
                "journal_day": day.format("%Y-%m-%d").to_string(),
                "mood": entry.mood,
                "prompt": entry.prompt,
                "raw_transcript": entry.raw_transcript,
                "summary": entry.summary,
                "tags": entry.tags,
                "title": entry.title,
            })
        })
        .collect();

    let encoded = serde_json::to_vec(&canonical).unwrap_or_default();
    let digest = Sha256::digest(&encoded);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

fn state_path(journals_dir: &Path) -> PathBuf {
    weekly_reviews_dir(journals_dir).join(STATE_FILENAME)
}

fn review_path(journals_dir: &Path, week_start: NaiveDate, encrypted: bool) -> PathBuf {
    let ext = if encrypted { "enc" } else { "json" };
    weekly_reviews_dir(journals_dir).join(format!("{}.{ext}", week_start.format("%Y-%m-%d")))
}

fn write_bytes_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Path has no parent"))?;
    fs::create_dir_all(parent)?;
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("review");
    let tmp_path = parent.join(format!(".{stem}.{}.tmp", Uuid::new_v4().simple()));

    let write_res = (|| -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(bytes)?;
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

fn write_text_atomically(path: &Path, text: &str) -> io::Result<()> {
    write_bytes_atomically(path, text.as_bytes())
}

fn load_state(journals_dir: &Path) -> PersistedState {
    let path = state_path(journals_dir);
    if !path.is_file() {
        return PersistedState::default();
    }
    let contents = match fs::read_to_string(&path) {
        Ok(c) => c,
        Err(err) => {
            warn!(
                "Ignoring unreadable Weekly Review state file {}: {err}",
                path.display()
            );
            return PersistedState::default();
        }
    };
    let mut parsed: PersistedState = match serde_json::from_str(&contents) {
        Ok(s) => s,
        Err(err) => {
            warn!(
                "Ignoring invalid Weekly Review state file {}: {err}",
                path.display()
            );
            return PersistedState::default();
        }
    };
    let unique: BTreeSet<String> = parsed
        .deleted_weeks
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    parsed.deleted_weeks = unique.into_iter().collect();
    parsed
}

fn save_state(journals_dir: &Path, state: &PersistedState) -> io::Result<()> {
    initialize_weekly_reviews_directories(journals_dir)?;
    let unique: BTreeSet<String> = state
        .deleted_weeks
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let payload = PersistedState {
        enabled: state.enabled,
        deleted_weeks: unique.into_iter().collect(),
    };
    let mut json = serde_json::to_string_pretty(&payload)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    json.push('\n');
    write_text_atomically(&state_path(journals_dir), &json)
}

/// Return whether opt-in Weekly Reviews are currently enabled.
pub fn is_enabled(journals_dir: &Path, default_enabled: bool) -> bool {
    let state = load_state(journals_dir);
    state.enabled.unwrap_or(default_enabled)
}

/// Persist the Author's opt-in preference for Weekly Reviews.
pub fn set_enabled(journals_dir: &Path, enabled: bool) -> io::Result<bool> {
    let mut state = load_state(journals_dir);
    state.enabled = Some(enabled);
    save_state(journals_dir, &state)?;
    Ok(enabled)
}

pub(crate) fn read_review_file(path: &Path, key: Option<&VaultKey>) -> Option<WeeklyReview> {
    if !path.is_file() {
        return None;
    }
    if path.file_name().and_then(|n| n.to_str()) == Some(STATE_FILENAME) {
        return None;
    }
    let contents = match key {
        Some(vault_key) => {
            let raw_bytes = match fs::read(path) {
                Ok(b) => b,
                Err(err) => {
                    warn!(
                        "Skipping unreadable encrypted Weekly Review file {}: {err}",
                        path.display()
                    );
                    return None;
                }
            };
            let decrypted = match vault_key.decrypt_bytes(&raw_bytes, WEEKLY_REVIEW_AAD) {
                Ok(plain) => plain,
                Err(err) => {
                    warn!(
                        "Skipping undecryptable Weekly Review file {}: {err}",
                        path.display()
                    );
                    return None;
                }
            };
            match String::from_utf8(decrypted) {
                Ok(text) => text,
                Err(err) => {
                    warn!(
                        "Skipping non-UTF8 Weekly Review file {}: {err}",
                        path.display()
                    );
                    return None;
                }
            }
        }
        None => match fs::read_to_string(path) {
            Ok(c) => c,
            Err(err) => {
                warn!(
                    "Skipping unreadable Weekly Review file {}: {err}",
                    path.display()
                );
                return None;
            }
        },
    };

    match serde_json::from_str::<WeeklyReview>(&contents) {
        Ok(review) => match review.validate_and_normalize() {
            Ok(valid) => Some(valid),
            Err(errs) => {
                warn!(
                    "Skipping invalid Weekly Review file {}: {} validation error(s)",
                    path.display(),
                    errs.len()
                );
                None
            }
        },
        Err(err) => {
            warn!(
                "Skipping invalid Weekly Review file {}: {err}",
                path.display()
            );
            None
        }
    }
}

pub(crate) fn save_review(
    journals_dir: &Path,
    review: &WeeklyReview,
    key: Option<&VaultKey>,
) -> io::Result<()> {
    initialize_weekly_reviews_directories(journals_dir)?;
    let path = review_path(journals_dir, review.week_start, key.is_some());
    let mut json = serde_json::to_string_pretty(review)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    json.push('\n');
    let payload = match key {
        Some(vault_key) => vault_key
            .encrypt_bytes(json.as_bytes(), WEEKLY_REVIEW_AAD)
            .map_err(|err| io::Error::other(err.to_string()))?,
        None => json.into_bytes(),
    };
    write_bytes_atomically(&path, &payload)
}

fn reconcile_outdated(
    journals_dir: &Path,
    mut review: WeeklyReview,
    week_entries: &[(NaiveDate, Entry)],
    now: DateTime<Utc>,
    key: Option<&VaultKey>,
) -> WeeklyReview {
    if review.outdated {
        return review;
    }
    let current_fingerprint = compute_source_fingerprint(week_entries);
    if current_fingerprint == review.source_fingerprint {
        return review;
    }
    review.outdated = true;
    review.outdated_at = Some(now);
    if let Err(err) = save_review(journals_dir, &review, key) {
        warn!(
            "Could not persist outdated flag for Weekly Review {}: {err}",
            review.week_start
        );
    }
    review
}

/// Load a single stored Weekly Review by its Monday `week_start`.
pub fn load_review(journals_dir: &Path, week_start: NaiveDate) -> Option<WeeklyReview> {
    load_review_with_key(journals_dir, week_start, None)
}

/// Load a single stored Weekly Review in plaintext or encrypted mode.
pub fn load_review_with_key(
    journals_dir: &Path,
    week_start: NaiveDate,
    key: Option<&VaultKey>,
) -> Option<WeeklyReview> {
    if week_start.weekday() != Weekday::Mon {
        return None;
    }
    read_review_file(&review_path(journals_dir, week_start, key.is_some()), key)
}

/// Return all stored Weekly Reviews newest-first, reconciling outdated status.
pub fn list_reviews(
    journals_dir: &Path,
    entries: &[Entry],
    day_boundary_hour: u32,
    now: DateTime<Utc>,
) -> Vec<WeeklyReview> {
    list_reviews_with_key(journals_dir, entries, day_boundary_hour, now, None)
}

/// Return all stored Weekly Reviews newest-first in plaintext or encrypted mode.
pub fn list_reviews_with_key(
    journals_dir: &Path,
    entries: &[Entry],
    day_boundary_hour: u32,
    now: DateTime<Utc>,
    key: Option<&VaultKey>,
) -> Vec<WeeklyReview> {
    let root = weekly_reviews_dir(journals_dir);
    if !root.is_dir() {
        return Vec::new();
    }

    let expected_ext = if key.is_some() { "enc" } else { "json" };
    let grouped = group_entries_by_week(entries, day_boundary_hour);
    let Ok(read_dir) = fs::read_dir(&root) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = read_dir
        .filter_map(|res| res.ok())
        .map(|item| item.path())
        .filter(|path| {
            path.is_file()
                && path.extension().and_then(|ext| ext.to_str()) == Some(expected_ext)
                && path.file_name().and_then(|n| n.to_str()) != Some(STATE_FILENAME)
        })
        .collect();
    paths.sort();

    let mut reviews = Vec::new();
    for path in paths {
        let Some(review) = read_review_file(&path, key) else {
            continue;
        };
        let week_entries = grouped
            .get(&review.week_start)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        reviews.push(reconcile_outdated(
            journals_dir,
            review,
            week_entries,
            now,
            key,
        ));
    }

    reviews.sort_by(|a, b| b.week_start.cmp(&a.week_start));
    reviews
}

/// Mark an existing Weekly Review outdated after a source Entry changes.
pub fn mark_week_outdated(
    journals_dir: &Path,
    week_start: NaiveDate,
    now: DateTime<Utc>,
) -> Option<WeeklyReview> {
    mark_week_outdated_with_key(journals_dir, week_start, now, None)
}

/// Mark an existing Weekly Review outdated in plaintext or encrypted mode.
pub fn mark_week_outdated_with_key(
    journals_dir: &Path,
    week_start: NaiveDate,
    now: DateTime<Utc>,
    key: Option<&VaultKey>,
) -> Option<WeeklyReview> {
    let mut existing = load_review_with_key(journals_dir, week_start, key)?;
    if existing.outdated {
        return Some(existing);
    }
    existing.outdated = true;
    existing.outdated_at = Some(now);
    if let Err(err) = save_review(journals_dir, &existing, key) {
        warn!(
            "Could not mark Weekly Review {} outdated: {err}",
            week_start
        );
    }
    Some(existing)
}

fn build_review(
    week_start: NaiveDate,
    week_entries: &[(NaiveDate, Entry)],
    draft: WeeklyReviewDraft,
    now: DateTime<Utc>,
) -> WeeklyReview {
    let mut ordered: Vec<(NaiveDate, Entry)> = week_entries.to_vec();
    ordered.sort_by(|a, b| {
        a.1.created_at
            .cmp(&b.1.created_at)
            .then_with(|| a.1.id.cmp(&b.1.id))
    });
    let entry_ids: Vec<Uuid> = ordered.iter().map(|(_, e)| e.id).collect();
    let count = entry_ids.len();
    WeeklyReview {
        id: Uuid::new_v4(),
        week_start,
        week_end: week_start + Duration::days(6),
        generated_at: now,
        is_model_interpretation: true,
        interpretation_label: WEEKLY_REVIEW_INTERPRETATION_LABEL.to_string(),
        title: draft.title,
        overview: draft.overview,
        themes: draft.themes,
        highlights: draft.highlights,
        open_threads: draft.open_threads,
        source_entry_ids: entry_ids,
        source_entry_count: count,
        source_fingerprint: compute_source_fingerprint(&ordered),
        outdated: false,
        outdated_at: None,
    }
}

/// Catch up Weekly Reviews for all completed Monday–Sunday weeks with Entries.
///
/// When Weekly Reviews are disabled, this is a no-op that never calls the model.
/// Completed weeks with zero Entries and weeks explicitly deleted by the Author
/// are skipped. Model errors are caught and returned cleanly so opening the app
/// is never blocked (ADR-0003).
pub async fn sync_completed_weeks(
    client: &reqwest::Client,
    settings: &Settings,
    entries: &[Entry],
    now: DateTime<Utc>,
) -> WeeklyReviewSyncResponse {
    sync_completed_weeks_with_key(client, settings, entries, now, None).await
}

pub async fn sync_completed_weeks_with_key(
    client: &reqwest::Client,
    settings: &Settings,
    entries: &[Entry],
    now: DateTime<Utc>,
    key: Option<&VaultKey>,
) -> WeeklyReviewSyncResponse {
    let journals_dir = &settings.journals_dir;
    let enabled = is_enabled(journals_dir, settings.weekly_reviews_enabled);
    if !enabled {
        return WeeklyReviewSyncResponse {
            enabled: false,
            generated_weeks: Vec::new(),
            reviews: Vec::new(),
            error: None,
        };
    }

    let grouped = group_entries_by_week(entries, settings.day_boundary_hour);
    let state = load_state(journals_dir);
    let deleted_weeks: BTreeSet<String> = state.deleted_weeks.into_iter().collect();

    let mut generated_weeks = Vec::new();
    let mut error_message: Option<String> = None;

    for (week_start, week_entries) in &grouped {
        if week_entries.is_empty() {
            continue;
        }
        if !is_week_completed(*week_start, now, settings.day_boundary_hour) {
            continue;
        }
        let week_key = week_start.format("%Y-%m-%d").to_string();
        if deleted_weeks.contains(&week_key) {
            continue;
        }
        if load_review_with_key(journals_dir, *week_start, key).is_some() {
            continue;
        }

        let Ok(week_end) = week_end_for(*week_start) else {
            continue;
        };

        match generate_weekly_review(client, settings, *week_start, week_end, week_entries).await {
            Ok(draft) => {
                let review = build_review(*week_start, week_entries, draft, now);
                if let Err(err) = save_review(journals_dir, &review, key) {
                    warn!("Could not save Weekly Review {week_start}: {err}");
                    error_message = Some("The Weekly Review could not be saved.".to_string());
                    continue;
                }
                generated_weeks.push(*week_start);
            }
            Err(ProcessingError::Unavailable) => {
                let api_err = ApiError::llm_unavailable();
                warn!(
                    "Could not generate Weekly Review for {week_start}..{week_end}: {}",
                    api_err.message
                );
                error_message = Some(api_err.message);
                break;
            }
            Err(err @ (ProcessingError::Failed | ProcessingError::Timeout)) => {
                let api_err = ApiError::from(err);
                warn!(
                    "Could not generate Weekly Review for {week_start}..{week_end}: {}",
                    api_err.message
                );
                error_message = Some(api_err.message);
                continue;
            }
        }
    }

    let reviews =
        list_reviews_with_key(journals_dir, entries, settings.day_boundary_hour, now, key);
    WeeklyReviewSyncResponse {
        enabled: true,
        generated_weeks,
        reviews,
        error: error_message,
    }
}

/// Regenerate the Weekly Review for `week_start` from its current Entries.
pub async fn regenerate_review(
    client: &reqwest::Client,
    settings: &Settings,
    week_start: NaiveDate,
    entries: &[Entry],
    now: DateTime<Utc>,
) -> Result<WeeklyReview, RegenerateError> {
    regenerate_review_with_key(client, settings, week_start, entries, now, None).await
}

pub async fn regenerate_review_with_key(
    client: &reqwest::Client,
    settings: &Settings,
    week_start: NaiveDate,
    entries: &[Entry],
    now: DateTime<Utc>,
    key: Option<&VaultKey>,
) -> Result<WeeklyReview, RegenerateError> {
    let week_end = week_end_for(week_start).map_err(|_| RegenerateError::InvalidWeekStart)?;
    let grouped = group_entries_by_week(entries, settings.day_boundary_hour);
    let week_entries = grouped.get(&week_start).map(Vec::as_slice).unwrap_or(&[]);
    if week_entries.is_empty() {
        return Err(RegenerateError::NoSourceEntries);
    }

    let draft = generate_weekly_review(client, settings, week_start, week_end, week_entries)
        .await
        .map_err(RegenerateError::Processing)?;

    let review = build_review(week_start, week_entries, draft, now);
    save_review(&settings.journals_dir, &review, key).map_err(RegenerateError::Io)?;

    let mut state = load_state(&settings.journals_dir);
    let week_key = week_start.format("%Y-%m-%d").to_string();
    if state.deleted_weeks.iter().any(|w| w == &week_key) {
        state.deleted_weeks.retain(|w| w != &week_key);
        save_state(&settings.journals_dir, &state).map_err(RegenerateError::Io)?;
    }

    Ok(review)
}

fn unique_trash_destination(trash_dir: &Path, filename: &str) -> PathBuf {
    let candidate = trash_dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }

    let path = Path::new(filename);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("review");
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

/// Move a Weekly Review to `.weekly-reviews/.trash` and prevent auto-regeneration.
pub fn delete_review(journals_dir: &Path, week_start: NaiveDate) -> io::Result<Option<PathBuf>> {
    delete_review_with_key(journals_dir, week_start, None)
}

pub fn delete_review_with_key(
    journals_dir: &Path,
    week_start: NaiveDate,
    key: Option<&VaultKey>,
) -> io::Result<Option<PathBuf>> {
    if week_start.weekday() != Weekday::Mon {
        return Ok(None);
    }
    let source_path = review_path(journals_dir, week_start, key.is_some());
    if !source_path.is_file() {
        return Ok(None);
    }

    let root = initialize_weekly_reviews_directories(journals_dir)?;
    let filename = source_path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "Invalid Weekly Review filename")
        })?;
    let destination = unique_trash_destination(&root.join(".trash"), filename);

    if let Err(rename_err) = fs::rename(&source_path, &destination) {
        fs::copy(&source_path, &destination).map_err(|_| rename_err)?;
        fs::remove_file(&source_path)?;
    }

    let mut state = load_state(journals_dir);
    let week_key = week_start.format("%Y-%m-%d").to_string();
    if !state.deleted_weeks.iter().any(|w| w == &week_key) {
        state.deleted_weeks.push(week_key);
        save_state(journals_dir, &state)?;
    }

    Ok(Some(destination))
}
