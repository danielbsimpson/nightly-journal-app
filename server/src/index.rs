//! Derived in-memory Entry index built from plaintext JSON files at startup.
//!
//! Files in `journals/` remain the single source of truth; this index lives
//! strictly in memory so listing and filtering Entries never re-reads every file.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use chrono::{DateTime, NaiveDate, Utc};
use uuid::Uuid;

use crate::journal::{journal_day_for, load_all_entries_with_key};
use crate::models::{Entry, EntryMetadata, Insights, Mood, MoodPoint, TagCount};
use crate::vault::VaultKey;

#[derive(Debug, Clone)]
struct IndexedEntry {
    id: Uuid,
    created_at: DateTime<Utc>,
    edited_at: Option<DateTime<Utc>>,
    title: String,
    summary: String,
    mood: Mood,
    tags: Vec<String>,
    audio_duration_seconds: f64,
    word_count: usize,
}

impl IndexedEntry {
    fn from_entry(entry: &Entry) -> Self {
        Self {
            id: entry.id,
            created_at: entry.created_at,
            edited_at: entry.edited_at,
            title: entry.title.clone(),
            summary: entry.summary.clone(),
            mood: entry.mood,
            tags: entry.tags.clone(),
            audio_duration_seconds: entry.audio_duration_seconds,
            word_count: entry.raw_transcript.split_whitespace().count(),
        }
    }

    fn matches_query(&self, terms: &[String]) -> bool {
        if terms.is_empty() {
            return true;
        }
        let haystack = format!("{}\n{}", self.title, self.summary).to_lowercase();
        terms.iter().all(|term| haystack.contains(term.as_str()))
    }

    fn to_metadata(&self, day_boundary_hour: u32) -> EntryMetadata {
        EntryMetadata {
            id: self.id,
            created_at: self.created_at,
            edited_at: self.edited_at,
            journal_day: journal_day_for(self.created_at, day_boundary_hour),
            title: self.title.clone(),
            mood: self.mood,
            tags: self.tags.clone(),
            audio_duration_seconds: self.audio_duration_seconds,
            valence: self.mood.valence(),
        }
    }
}

/// Strictly in-memory Entry metadata index.
#[derive(Debug, Default)]
pub struct EntryIndex {
    entries: HashMap<Uuid, IndexedEntry>,
}

impl EntryIndex {
    pub fn new() -> Self {
        Self::default()
    }

    /// Scan `journals_dir` and replace the in-memory index from disk (plaintext mode).
    pub fn rebuild(&mut self, journals_dir: &Path) -> usize {
        self.rebuild_with_key(journals_dir, None)
    }

    /// Scan `journals_dir` and replace the in-memory index using plaintext or encrypted storage.
    pub fn rebuild_with_key(&mut self, journals_dir: &Path, key: Option<&VaultKey>) -> usize {
        self.entries = load_all_entries_with_key(journals_dir, key)
            .into_iter()
            .map(|entry| (entry.id, IndexedEntry::from_entry(&entry)))
            .collect();
        self.entries.len()
    }

    /// Immediately wipe all Entries from the in-memory index (used on lock / idle auto-lock).
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Number of Entries currently held in the in-memory index.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Return `true` if no Entries are currently held in the in-memory index.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Insert or update a single Entry in the index.
    pub fn upsert(&mut self, entry: &Entry) {
        self.entries
            .insert(entry.id, IndexedEntry::from_entry(entry));
    }

    /// Remove an Entry from the index if present.
    pub fn remove(&mut self, entry_id: Uuid) -> bool {
        self.entries.remove(&entry_id).is_some()
    }

    /// Return Entry metadata ordered newest-first, filtered by optional query, Mood, and Tag.
    pub fn list_entries(
        &self,
        day_boundary_hour: u32,
        query: Option<&str>,
        mood: Option<Mood>,
        tag: Option<&str>,
    ) -> Vec<EntryMetadata> {
        let terms: Vec<String> = query
            .unwrap_or("")
            .split_whitespace()
            .map(|t| t.to_lowercase())
            .collect();
        let normalized_tag = tag
            .map(|t| t.trim().to_lowercase())
            .filter(|t| !t.is_empty());

        let mut matched: Vec<&IndexedEntry> = self
            .entries
            .values()
            .filter(|item| mood.is_none_or(|m| item.mood == m))
            .filter(|item| {
                normalized_tag
                    .as_ref()
                    .is_none_or(|t| item.tags.iter().any(|existing| existing == t))
            })
            .filter(|item| item.matches_query(&terms))
            .collect();

        matched.sort_by(|a, b| {
            b.created_at
                .cmp(&a.created_at)
                .then_with(|| b.id.to_string().cmp(&a.id.to_string()))
        });

        matched
            .into_iter()
            .map(|item| item.to_metadata(day_boundary_hour))
            .collect()
    }

    /// Return Tag usage counts across active Entries, most frequent first, then alphabetically.
    fn sorted_tag_counts<'a>(entries: impl Iterator<Item = &'a IndexedEntry>) -> Vec<TagCount> {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for entry in entries {
            for tag in &entry.tags {
                *counts.entry(tag.as_str()).or_insert(0) += 1;
            }
        }
        let mut pairs: Vec<(&str, usize)> = counts.into_iter().collect();
        pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        pairs
            .into_iter()
            .map(|(tag, count)| TagCount {
                tag: tag.to_string(),
                count,
            })
            .collect()
    }

    /// Return unique Tags across active Entries, most frequent first, then alphabetically.
    pub fn list_tags(&self) -> Vec<String> {
        Self::sorted_tag_counts(self.entries.values())
            .into_iter()
            .map(|item| item.tag)
            .collect()
    }

    /// Compute Mood over time, frequent Tags, totals, and Streak from the in-memory index.
    pub fn insights(
        &self,
        day_boundary_hour: u32,
        now: DateTime<Utc>,
        range: std::ops::RangeInclusive<NaiveDate>,
    ) -> Insights {
        let current_journal_day = journal_day_for(now, day_boundary_hour);

        let mut journal_days = HashSet::new();
        let mut chronological: Vec<_> = self
            .entries
            .values()
            .filter(|entry| {
                let day = journal_day_for(entry.created_at, day_boundary_hour);
                journal_days.insert(day);
                range.contains(&day)
            })
            .collect();
        chronological.sort_by(|a, b| {
            a.created_at
                .cmp(&b.created_at)
                .then_with(|| a.id.to_string().cmp(&b.id.to_string()))
        });

        let mut mood_over_time = Vec::with_capacity(chronological.len());
        let mut total_words = 0usize;

        for item in &chronological {
            let entry_day = journal_day_for(item.created_at, day_boundary_hour);
            total_words += item.word_count;
            mood_over_time.push(MoodPoint {
                entry_id: item.id,
                journal_day: entry_day,
                created_at: item.created_at,
                title: item.title.clone(),
                mood: item.mood,
                valence: item.mood.valence(),
            });
        }

        Insights {
            range: (range != (NaiveDate::MIN..=NaiveDate::MAX)).then_some(range),
            total_entries: chronological.len(),
            total_words,
            current_streak: compute_streak(&journal_days, current_journal_day),
            current_journal_day,
            mood_over_time,
            frequent_tags: Self::sorted_tag_counts(chronological.iter().copied()),
        }
    }
}

/// Count consecutive Journal Days with Entries, preserving an active Streak
/// while the current Journal Day has not yet ended unwritten.
fn compute_streak(journal_days: &HashSet<NaiveDate>, current_journal_day: NaiveDate) -> usize {
    let mut cursor = if journal_days.contains(&current_journal_day) {
        current_journal_day
    } else if let Some(yesterday) = current_journal_day.pred_opt()
        && journal_days.contains(&yesterday)
    {
        yesterday
    } else {
        return 0;
    };

    let mut streak = 0usize;
    while journal_days.contains(&cursor) {
        streak += 1;
        match cursor.pred_opt() {
            Some(prev) => cursor = prev,
            None => break,
        }
    }
    streak
}
