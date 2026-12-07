//! Derived in-memory Entry index built from plaintext JSON files at startup.
//!
//! Files in `journals/` remain the single source of truth; this index lives
//! strictly in memory so listing and filtering Entries never re-reads every file.

use std::collections::HashMap;
use std::path::Path;

use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::journal::{journal_day_for, load_all_entries};
use crate::models::{Entry, EntryMetadata, Mood};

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

    /// Scan `journals_dir` and replace the in-memory index from disk.
    pub fn rebuild(&mut self, journals_dir: &Path) -> usize {
        self.entries = load_all_entries(journals_dir)
            .into_iter()
            .map(|entry| (entry.id, IndexedEntry::from_entry(&entry)))
            .collect();
        self.entries.len()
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

    /// Return unique Tags across active Entries, most frequent first, then alphabetically.
    pub fn list_tags(&self) -> Vec<String> {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for entry in self.entries.values() {
            for tag in &entry.tags {
                *counts.entry(tag.as_str()).or_insert(0) += 1;
            }
        }
        let mut pairs: Vec<(&str, usize)> = counts.into_iter().collect();
        pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        pairs.into_iter().map(|(tag, _)| tag.to_string()).collect()
    }
}
