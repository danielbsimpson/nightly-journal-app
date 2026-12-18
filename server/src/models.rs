//! Domain models matching the Voice Journal plaintext Entry JSON schema.

use chrono::{DateTime, Datelike, Duration, NaiveDate, Utc, Weekday};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::config::MAX_RECORDING_SECONDS;
use crate::errors::FieldError;

pub const MAX_TITLE_CHARS: usize = 300;
pub const MAX_SUMMARY_CHARS: usize = 20_000;
pub const MAX_TRANSCRIPT_CHARS: usize = 100_000;
pub const MAX_PROMPT_CHARS: usize = 500;
pub const MAX_TAG_CHARS: usize = 64;
pub const MAX_ACTION_ITEMS: usize = 50;
pub const MAX_ACTION_ITEM_CHARS: usize = 500;
pub const MAX_QUERY_CHARS: usize = 200;
pub const MAX_EXISTING_TAGS: usize = 200;
pub const MAX_WEEKLY_REVIEW_ITEMS: usize = 8;
pub const MAX_WEEKLY_THEME_CHARS: usize = 120;
pub const MAX_WEEKLY_NOTE_CHARS: usize = 300;
pub const WEEKLY_REVIEW_INTERPRETATION_LABEL: &str = "Model interpretation";

/// Fixed, closed emotional tone vocabulary matching `GLOSSARY.md` and Python `Mood`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mood {
    Grateful,
    Excited,
    Hopeful,
    Reflective,
    Neutral,
    Anxious,
    Frustrated,
    Sad,
}

impl Mood {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Grateful => "grateful",
            Self::Excited => "excited",
            Self::Hopeful => "hopeful",
            Self::Reflective => "reflective",
            Self::Neutral => "neutral",
            Self::Anxious => "anxious",
            Self::Frustrated => "frustrated",
            Self::Sad => "sad",
        }
    }

    pub fn valence(self) -> i8 {
        match self {
            Mood::Grateful | Mood::Excited | Mood::Hopeful => 1,
            Mood::Reflective | Mood::Neutral => 0,
            Mood::Anxious | Mood::Frustrated | Mood::Sad => -1,
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "grateful" => Some(Self::Grateful),
            "excited" => Some(Self::Excited),
            "hopeful" => Some(Self::Hopeful),
            "reflective" => Some(Self::Reflective),
            "neutral" => Some(Self::Neutral),
            "anxious" => Some(Self::Anxious),
            "frustrated" => Some(Self::Frustrated),
            "sad" => Some(Self::Sad),
            _ => None,
        }
    }
}

pub fn normalize_tags(tags: &[String], errors: &mut Vec<FieldError>) -> Vec<String> {
    if tags.len() < 3 {
        errors.push(FieldError::new("tags", "Must contain at least 3 item(s)."));
    } else if tags.len() > 5 {
        errors.push(FieldError::new("tags", "Must contain at most 5 item(s)."));
    }

    let mut cleaned = Vec::with_capacity(tags.len());
    for tag in tags {
        let stripped = tag.trim().to_lowercase();
        if stripped.is_empty() {
            errors.push(FieldError::new("tags", "Tags must not be blank."));
        } else if stripped.chars().count() > MAX_TAG_CHARS {
            errors.push(FieldError::new(
                "tags",
                format!("Each tag must be at most {MAX_TAG_CHARS} characters."),
            ));
        } else {
            cleaned.push(stripped);
        }
    }
    cleaned
}

pub fn validate_action_items(items: &[String], errors: &mut Vec<FieldError>) -> Vec<String> {
    if items.len() > MAX_ACTION_ITEMS {
        errors.push(FieldError::new(
            "action_items",
            format!("Must contain at most {MAX_ACTION_ITEMS} item(s)."),
        ));
    }

    let mut cleaned = Vec::with_capacity(items.len());
    for item in items {
        let stripped = item.trim().to_string();
        if stripped.is_empty() {
            errors.push(FieldError::new(
                "action_items",
                "Action items must not be blank.",
            ));
        } else if stripped.chars().count() > MAX_ACTION_ITEM_CHARS {
            errors.push(FieldError::new(
                "action_items",
                format!("Each action item must be at most {MAX_ACTION_ITEM_CHARS} characters."),
            ));
        } else {
            cleaned.push(stripped);
        }
    }
    cleaned
}

pub fn validate_optional_prompt(
    value: Option<&str>,
    errors: &mut Vec<FieldError>,
) -> Option<String> {
    let raw = value?;
    let stripped = raw.trim().to_string();
    if stripped.is_empty() {
        errors.push(FieldError::new("prompt", "Prompt must not be blank."));
        return None;
    }
    if stripped.chars().count() > MAX_PROMPT_CHARS {
        errors.push(FieldError::new(
            "prompt",
            format!("Must be at most {MAX_PROMPT_CHARS} characters."),
        ));
        return None;
    }
    Some(stripped)
}

fn validate_non_blank_text(
    field: &str,
    value: &str,
    max_chars: usize,
    errors: &mut Vec<FieldError>,
) {
    if value.trim().is_empty() {
        errors.push(FieldError::new(field, "Must not be blank."));
    } else if value.chars().count() > max_chars {
        errors.push(FieldError::new(
            field,
            format!("Must be at most {max_chars} characters."),
        ));
    }
}

/// Request body for `POST /entries`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntryCreate {
    pub title: String,
    pub summary: String,
    pub mood: Mood,
    pub tags: Vec<String>,
    #[serde(default)]
    pub action_items: Vec<String>,
    pub raw_transcript: String,
    pub audio_duration_seconds: f64,
    #[serde(default)]
    pub prompt: Option<String>,
}

impl EntryCreate {
    pub fn into_entry(self, created_at: DateTime<Utc>) -> Result<Entry, Vec<FieldError>> {
        let mut errors = Vec::new();
        validate_non_blank_text("title", &self.title, MAX_TITLE_CHARS, &mut errors);
        validate_non_blank_text("summary", &self.summary, MAX_SUMMARY_CHARS, &mut errors);
        validate_non_blank_text(
            "raw_transcript",
            &self.raw_transcript,
            MAX_TRANSCRIPT_CHARS,
            &mut errors,
        );

        let tags = normalize_tags(&self.tags, &mut errors);
        let action_items = validate_action_items(&self.action_items, &mut errors);
        let prompt = validate_optional_prompt(self.prompt.as_deref(), &mut errors);

        if !self.audio_duration_seconds.is_finite() || self.audio_duration_seconds <= 0.0 {
            errors.push(FieldError::new(
                "audio_duration_seconds",
                "Must be greater than 0.",
            ));
        } else if self.audio_duration_seconds > MAX_RECORDING_SECONDS {
            errors.push(FieldError::new(
                "audio_duration_seconds",
                format!("Must be at most {MAX_RECORDING_SECONDS}."),
            ));
        }

        if !errors.is_empty() {
            return Err(errors);
        }

        Ok(Entry {
            id: Uuid::new_v4(),
            created_at,
            edited_at: None,
            title: self.title,
            summary: self.summary,
            mood: self.mood,
            tags,
            action_items,
            raw_transcript: self.raw_transcript,
            audio_duration_seconds: self.audio_duration_seconds,
            prompt,
        })
    }
}

/// Saved plaintext Entry matching the Python JSON schema 1:1.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    pub id: Uuid,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub edited_at: Option<DateTime<Utc>>,
    pub title: String,
    pub summary: String,
    pub mood: Mood,
    pub tags: Vec<String>,
    #[serde(default)]
    pub action_items: Vec<String>,
    pub raw_transcript: String,
    pub audio_duration_seconds: f64,
    #[serde(default)]
    pub prompt: Option<String>,
}

impl Entry {
    /// Validate and normalize an Entry loaded from disk to match Python's `Entry.model_validate_json`.
    pub fn validate_and_normalize(mut self) -> Result<Self, Vec<FieldError>> {
        let mut errors = Vec::new();
        validate_non_blank_text("title", &self.title, MAX_TITLE_CHARS, &mut errors);
        validate_non_blank_text("summary", &self.summary, MAX_SUMMARY_CHARS, &mut errors);
        validate_non_blank_text(
            "raw_transcript",
            &self.raw_transcript,
            MAX_TRANSCRIPT_CHARS,
            &mut errors,
        );
        self.tags = normalize_tags(&self.tags, &mut errors);
        self.action_items = validate_action_items(&self.action_items, &mut errors);
        self.prompt = validate_optional_prompt(self.prompt.as_deref(), &mut errors);

        if !self.audio_duration_seconds.is_finite() || self.audio_duration_seconds <= 0.0 {
            errors.push(FieldError::new(
                "audio_duration_seconds",
                "Must be greater than 0.",
            ));
        } else if self.audio_duration_seconds > MAX_RECORDING_SECONDS {
            errors.push(FieldError::new(
                "audio_duration_seconds",
                format!("Must be at most {MAX_RECORDING_SECONDS}."),
            ));
        }

        if !errors.is_empty() {
            return Err(errors);
        }
        Ok(self)
    }
}

/// Request body for `PATCH /entries/{id}`.
/// Immutable record fields (`raw_transcript`, `id`, `created_at`, `audio_duration_seconds`,
/// `edited_at`, `prompt`) are forbidden via `deny_unknown_fields`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntryUpdate {
    #[serde(default, deserialize_with = "deserialize_explicit_field")]
    pub title: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_explicit_field")]
    pub summary: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_explicit_field")]
    pub mood: Option<Option<Mood>>,
    #[serde(default, deserialize_with = "deserialize_explicit_field")]
    pub tags: Option<Option<Vec<String>>>,
    #[serde(default, deserialize_with = "deserialize_explicit_field")]
    pub action_items: Option<Option<Vec<String>>>,
}

fn deserialize_explicit_field<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Ok(Some(Option::deserialize(deserializer)?))
}

#[derive(Debug)]
pub struct ValidatedEntryUpdate {
    pub title: Option<String>,
    pub summary: Option<String>,
    pub mood: Option<Mood>,
    pub tags: Option<Vec<String>>,
    pub action_items: Option<Vec<String>>,
}

impl EntryUpdate {
    pub fn validate(self) -> Result<ValidatedEntryUpdate, Vec<FieldError>> {
        let mut errors = Vec::new();
        let any_present = self.title.is_some()
            || self.summary.is_some()
            || self.mood.is_some()
            || self.tags.is_some()
            || self.action_items.is_some();

        if !any_present {
            errors.push(FieldError::new(
                "request",
                "At least one editable field must be provided.",
            ));
            return Err(errors);
        }

        let title = match self.title {
            Some(Some(val)) => {
                validate_non_blank_text("title", &val, MAX_TITLE_CHARS, &mut errors);
                Some(val)
            }
            Some(None) => {
                errors.push(FieldError::new("title", "Title must not be null."));
                None
            }
            None => None,
        };

        let summary = match self.summary {
            Some(Some(val)) => {
                validate_non_blank_text("summary", &val, MAX_SUMMARY_CHARS, &mut errors);
                Some(val)
            }
            Some(None) => {
                errors.push(FieldError::new("summary", "Summary must not be null."));
                None
            }
            None => None,
        };

        let mood = match self.mood {
            Some(Some(val)) => Some(val),
            Some(None) => {
                errors.push(FieldError::new("mood", "Mood must not be null."));
                None
            }
            None => None,
        };

        let tags = match self.tags {
            Some(Some(val)) => Some(normalize_tags(&val, &mut errors)),
            Some(None) => {
                errors.push(FieldError::new("tags", "Tags must not be null."));
                None
            }
            None => None,
        };

        let action_items = match self.action_items {
            Some(Some(val)) => Some(validate_action_items(&val, &mut errors)),
            Some(None) => {
                errors.push(FieldError::new(
                    "action_items",
                    "Action items must not be null.",
                ));
                None
            }
            None => None,
        };

        if !errors.is_empty() {
            return Err(errors);
        }

        Ok(ValidatedEntryUpdate {
            title,
            summary,
            mood,
            tags,
            action_items,
        })
    }
}

/// Lightweight Entry representation returned by `GET /entries`.
#[derive(Debug, Clone, Serialize)]
pub struct EntryMetadata {
    pub id: Uuid,
    pub created_at: DateTime<Utc>,
    pub edited_at: Option<DateTime<Utc>>,
    pub journal_day: NaiveDate,
    pub title: String,
    pub mood: Mood,
    pub tags: Vec<String>,
    pub audio_duration_seconds: f64,
    pub valence: i8,
}

/// Full Entry returned by `GET /entries/{id}` and `PATCH /entries/{id}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EntryDetail {
    #[serde(flatten)]
    pub entry: Entry,
    pub journal_day: NaiveDate,
    pub valence: i8,
}

impl EntryDetail {
    pub fn from_entry(entry: Entry, journal_day: NaiveDate) -> Self {
        let valence = entry.mood.valence();
        Self {
            entry,
            journal_day,
            valence,
        }
    }
}

/// A single Entry's Mood positioned on the fixed Valence scale over time.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct MoodPoint {
    pub entry_id: Uuid,
    pub journal_day: NaiveDate,
    pub created_at: DateTime<Utc>,
    pub title: String,
    pub mood: Mood,
    pub valence: i8,
}

/// Usage frequency of a Tag across active Entries.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TagCount {
    pub tag: String,
    pub count: usize,
}

/// Aggregated Mood trends, frequent Tags, Streak, and totals for `GET /insights`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Insights {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<std::ops::RangeInclusive<NaiveDate>>,
    pub total_entries: usize,
    pub total_words: usize,
    pub current_streak: usize,
    pub current_journal_day: NaiveDate,
    pub mood_over_time: Vec<MoodPoint>,
    pub frequent_tags: Vec<TagCount>,
}

/// Response body of `POST /transcribe`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TranscriptionResponse {
    pub transcript: String,
    pub audio_duration_seconds: f64,
}

/// Uncommitted processed Draft returned by `POST /process` and `POST /entries/{id}/reprocess`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    pub title: String,
    pub summary: String,
    pub mood: Mood,
    pub tags: Vec<String>,
    #[serde(default)]
    pub action_items: Vec<String>,
}

impl Draft {
    pub fn validate_and_normalize(mut self) -> Result<Self, Vec<FieldError>> {
        let mut errors = Vec::new();
        validate_non_blank_text("title", &self.title, MAX_TITLE_CHARS, &mut errors);
        validate_non_blank_text("summary", &self.summary, MAX_SUMMARY_CHARS, &mut errors);
        self.tags = normalize_tags(&self.tags, &mut errors);
        self.action_items = validate_action_items(&self.action_items, &mut errors);

        if !errors.is_empty() {
            return Err(errors);
        }
        self.title = self.title.trim().to_string();
        self.summary = self.summary.trim().to_string();
        Ok(self)
    }
}

/// Request body for `POST /process`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessRequest {
    pub transcript: String,
    #[serde(default)]
    pub existing_tags: Vec<String>,
    #[serde(default)]
    pub prompt: Option<String>,
}

#[derive(Debug)]
pub struct ValidatedProcessRequest {
    pub transcript: String,
    pub existing_tags: Vec<String>,
    pub prompt: Option<String>,
}

impl ProcessRequest {
    pub fn validate(self) -> Result<ValidatedProcessRequest, Vec<FieldError>> {
        let mut errors = Vec::new();
        validate_non_blank_text(
            "transcript",
            &self.transcript,
            MAX_TRANSCRIPT_CHARS,
            &mut errors,
        );

        if self.existing_tags.len() > MAX_EXISTING_TAGS {
            errors.push(FieldError::new(
                "existing_tags",
                format!("Must contain at most {MAX_EXISTING_TAGS} item(s)."),
            ));
        }
        let mut cleaned_tags = Vec::with_capacity(self.existing_tags.len());
        for tag in &self.existing_tags {
            let stripped = tag.trim().to_lowercase();
            if stripped.is_empty() {
                errors.push(FieldError::new("existing_tags", "Tags must not be blank."));
            } else if stripped.chars().count() > MAX_TAG_CHARS {
                errors.push(FieldError::new(
                    "existing_tags",
                    format!("Each tag must be at most {MAX_TAG_CHARS} characters."),
                ));
            } else {
                cleaned_tags.push(stripped);
            }
        }

        let prompt = validate_optional_prompt(self.prompt.as_deref(), &mut errors);

        if !errors.is_empty() {
            return Err(errors);
        }

        Ok(ValidatedProcessRequest {
            transcript: self.transcript,
            existing_tags: cleaned_tags,
            prompt,
        })
    }
}

fn validate_non_blank_strings(
    field: &str,
    items: &[String],
    min_items: usize,
    max_items: usize,
    max_chars: usize,
    errors: &mut Vec<FieldError>,
) -> Vec<String> {
    if items.len() < min_items {
        errors.push(FieldError::new(
            field,
            format!("Must contain at least {min_items} item(s)."),
        ));
    } else if items.len() > max_items {
        errors.push(FieldError::new(
            field,
            format!("Must contain at most {max_items} item(s)."),
        ));
    }

    let mut cleaned = Vec::with_capacity(items.len());
    for item in items {
        let stripped = item.trim().to_string();
        if stripped.is_empty() {
            errors.push(FieldError::new(
                field,
                format!("{field} must not be blank."),
            ));
        } else if stripped.chars().count() > max_chars {
            errors.push(FieldError::new(
                field,
                format!("Each {field} item must be at most {max_chars} characters."),
            ));
        } else {
            cleaned.push(stripped);
        }
    }
    cleaned
}

/// Model-generated Weekly Review payload before persistence metadata is added.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WeeklyReviewDraft {
    pub title: String,
    pub overview: String,
    pub themes: Vec<String>,
    #[serde(default)]
    pub highlights: Vec<String>,
    #[serde(default)]
    pub open_threads: Vec<String>,
}

impl WeeklyReviewDraft {
    pub fn validate_and_normalize(mut self) -> Result<Self, Vec<FieldError>> {
        let mut errors = Vec::new();
        validate_non_blank_text("title", &self.title, MAX_TITLE_CHARS, &mut errors);
        validate_non_blank_text("overview", &self.overview, MAX_SUMMARY_CHARS, &mut errors);
        self.themes = validate_non_blank_strings(
            "themes",
            &self.themes,
            1,
            MAX_WEEKLY_REVIEW_ITEMS,
            MAX_WEEKLY_THEME_CHARS,
            &mut errors,
        );
        self.highlights = validate_non_blank_strings(
            "highlights",
            &self.highlights,
            0,
            MAX_WEEKLY_REVIEW_ITEMS,
            MAX_WEEKLY_NOTE_CHARS,
            &mut errors,
        );
        self.open_threads = validate_non_blank_strings(
            "open_threads",
            &self.open_threads,
            0,
            MAX_WEEKLY_REVIEW_ITEMS,
            MAX_WEEKLY_NOTE_CHARS,
            &mut errors,
        );

        if !errors.is_empty() {
            return Err(errors);
        }
        self.title = self.title.trim().to_string();
        self.overview = self.overview.trim().to_string();
        Ok(self)
    }
}

fn default_true() -> bool {
    true
}

fn default_interpretation_label() -> String {
    WEEKLY_REVIEW_INTERPRETATION_LABEL.to_string()
}

/// A stored model interpretation spanning one Monday–Sunday Journal Day week.
///
/// Stored separately from Entries and never counted toward a Streak.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WeeklyReview {
    pub id: Uuid,
    pub week_start: NaiveDate,
    pub week_end: NaiveDate,
    pub generated_at: DateTime<Utc>,
    #[serde(default = "default_true")]
    pub is_model_interpretation: bool,
    #[serde(default = "default_interpretation_label")]
    pub interpretation_label: String,
    pub title: String,
    pub overview: String,
    pub themes: Vec<String>,
    #[serde(default)]
    pub highlights: Vec<String>,
    #[serde(default)]
    pub open_threads: Vec<String>,
    pub source_entry_ids: Vec<Uuid>,
    pub source_entry_count: usize,
    pub source_fingerprint: String,
    #[serde(default)]
    pub outdated: bool,
    #[serde(default)]
    pub outdated_at: Option<DateTime<Utc>>,
}

impl WeeklyReview {
    pub fn validate_and_normalize(mut self) -> Result<Self, Vec<FieldError>> {
        let mut errors = Vec::new();
        validate_non_blank_text("title", &self.title, MAX_TITLE_CHARS, &mut errors);
        validate_non_blank_text("overview", &self.overview, MAX_SUMMARY_CHARS, &mut errors);
        self.themes = validate_non_blank_strings(
            "themes",
            &self.themes,
            1,
            MAX_WEEKLY_REVIEW_ITEMS,
            MAX_WEEKLY_THEME_CHARS,
            &mut errors,
        );
        self.highlights = validate_non_blank_strings(
            "highlights",
            &self.highlights,
            0,
            MAX_WEEKLY_REVIEW_ITEMS,
            MAX_WEEKLY_NOTE_CHARS,
            &mut errors,
        );
        self.open_threads = validate_non_blank_strings(
            "open_threads",
            &self.open_threads,
            0,
            MAX_WEEKLY_REVIEW_ITEMS,
            MAX_WEEKLY_NOTE_CHARS,
            &mut errors,
        );

        if self.week_start.weekday() != Weekday::Mon {
            errors.push(FieldError::new("week_start", "Must be a Monday."));
        }
        if self.week_end != self.week_start + Duration::days(6) {
            errors.push(FieldError::new(
                "week_end",
                "Must be the Sunday 6 days after week_start.",
            ));
        }
        if !self.is_model_interpretation {
            errors.push(FieldError::new(
                "is_model_interpretation",
                "Weekly Reviews must always be labeled as model interpretations.",
            ));
        }
        if self.source_entry_ids.is_empty() {
            errors.push(FieldError::new(
                "source_entry_ids",
                "Must contain at least 1 source Entry ID.",
            ));
        }
        if self.source_entry_count != self.source_entry_ids.len() {
            errors.push(FieldError::new(
                "source_entry_count",
                "Must match source_entry_ids length.",
            ));
        }
        if self.source_fingerprint.trim().is_empty() {
            errors.push(FieldError::new("source_fingerprint", "Must not be blank."));
        }

        if !errors.is_empty() {
            return Err(errors);
        }

        self.title = self.title.trim().to_string();
        self.overview = self.overview.trim().to_string();
        if self.interpretation_label.trim().is_empty() {
            self.interpretation_label = WEEKLY_REVIEW_INTERPRETATION_LABEL.to_string();
        }
        Ok(self)
    }
}

/// Response of `GET /weekly-reviews/settings` and `PUT /weekly-reviews/settings`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WeeklyReviewSettings {
    pub enabled: bool,
}

/// Request body of `PUT /weekly-reviews/settings`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeeklyReviewSettingsRequest {
    pub enabled: bool,
}

/// Request body of `POST /weekly-reviews/{week_start}/regenerate`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeeklyReviewRegenerateRequest {
    pub confirmed: bool,
}

/// Response of `GET /weekly-reviews`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WeeklyReviewListResponse {
    pub enabled: bool,
    pub reviews: Vec<WeeklyReview>,
}

/// Response of `POST /weekly-reviews/sync`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WeeklyReviewSyncResponse {
    pub enabled: bool,
    pub generated_weeks: Vec<NaiveDate>,
    pub reviews: Vec<WeeklyReview>,
    pub error: Option<String>,
}
