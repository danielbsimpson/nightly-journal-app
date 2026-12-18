//! Structured Draft processing client for the managed `llama-server` sidecar.
//!
//! Processing is a pure function: it never touches disk, uses llama.cpp's
//! JSON-schema grammar constraint, retries once with a repair prompt on
//! validation failure within a single shared deadline, and maps failures to
//! stable ADR-0003 error envelopes.

use std::time::{Duration, Instant};

use chrono::NaiveDate;
use serde::Deserialize;
use serde_json::{Value, json};
use tracing::{error, warn};

use crate::config::Settings;
use crate::errors::ApiError;
use crate::models::{Draft, Entry, MAX_WEEKLY_REVIEW_ITEMS, WeeklyReviewDraft};

const SYSTEM_PROMPT: &str = concat!(
    "You are a thoughtful, non-judgmental journaling assistant. The author ",
    "speaks their thoughts aloud; you turn the raw spoken transcript into a ",
    "structured journal draft. You never advise, diagnose, or judge — you ",
    "condense and reflect back what was said, in the author's own voice. ",
    "If an optional Prompt is provided, use it only as context for what the ",
    "author was responding to; base the draft on the transcript.\n",
    "Return ONLY a JSON object with these fields:\n",
    "- title: a short, meaningful title (max 10 words)\n",
    "- summary: a clear, first-person summary (2-4 sentences) condensing the ",
    "rambling transcript into clean paragraphs\n",
    "- mood: exactly one of [grateful, excited, hopeful, reflective, neutral, anxious, frustrated, sad]\n",
    "- tags: array of 3-5 lowercase topic tags\n",
    "- action_items: array of any tasks or commitments the author mentioned ",
    "(empty if none)"
);

const WEEKLY_REVIEW_SYSTEM_PROMPT: &str = concat!(
    "You are a thoughtful, non-judgmental journaling assistant producing a ",
    "Weekly Review across one Monday–Sunday week of Journal Days. Your output ",
    "is explicitly a model interpretation, not a journal entry. Never advise, ",
    "diagnose, score, or invent events that are not present in the provided ",
    "Entries. Synthesize recurring themes, notable moments, and open threads ",
    "grounding every observation in the Entries provided.\n",
    "Return ONLY a JSON object with these fields:\n",
    "- title: a short, descriptive title for the week (max 10 words)\n",
    "- overview: a clear, grounded 2-4 sentence synthesis of the week\n",
    "- themes: array of 1-8 concise recurring themes from the week\n",
    "- highlights: array of 0-8 notable moments or shifts from the week\n",
    "- open_threads: array of 0-8 unresolved questions, tensions, or ",
    "commitments mentioned across the week (empty if none)"
);

#[derive(Debug)]
pub enum ProcessingError {
    Unavailable,
    Failed,
    Timeout,
}

impl From<ProcessingError> for ApiError {
    fn from(err: ProcessingError) -> Self {
        match err {
            ProcessingError::Unavailable => ApiError::llm_unavailable(),
            ProcessingError::Failed => ApiError::processing_failed(),
            ProcessingError::Timeout => ApiError::processing_timeout(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct ChatCompletionResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Debug, Deserialize)]
struct ChatChoice {
    message: ChatMessage,
}

#[derive(Debug, Deserialize)]
struct ChatMessage {
    content: Option<String>,
}

/// Turn a verbatim Transcript into a validated `Draft` via `llama-server`.
pub async fn process_transcript(
    client: &reqwest::Client,
    settings: &Settings,
    transcript: &str,
    existing_tags: &[String],
    prompt: Option<&str>,
) -> Result<Draft, ProcessingError> {
    let deadline = Instant::now() + Duration::from_millis(settings.process_timeout_ms);
    let mut messages = vec![
        json!({ "role": "system", "content": SYSTEM_PROMPT }),
        json!({ "role": "user", "content": build_user_prompt(transcript, existing_tags, prompt) }),
    ];

    let first_content = complete_chat(
        client,
        settings,
        &messages,
        deadline,
        "draft",
        draft_json_schema(),
    )
    .await?;
    match parse_and_validate_draft(&first_content) {
        Ok(draft) => Ok(draft),
        Err(first_err) => {
            warn!("Draft failed validation; retrying with repair prompt: {first_err}");
            messages.push(json!({ "role": "assistant", "content": first_content }));
            messages.push(json!({ "role": "user", "content": build_repair_prompt(&first_err) }));

            let repaired_content = complete_chat(
                client,
                settings,
                &messages,
                deadline,
                "draft",
                draft_json_schema(),
            )
            .await?;
            parse_and_validate_draft(&repaired_content).map_err(|repair_err| {
                error!("Draft still invalid after repair attempt: {repair_err}");
                ProcessingError::Failed
            })
        }
    }
}

/// Generate a Weekly Review interpretation across one week's Entries via `llama-server`.
pub async fn generate_weekly_review(
    client: &reqwest::Client,
    settings: &Settings,
    week_start: NaiveDate,
    week_end: NaiveDate,
    entries: &[(NaiveDate, Entry)],
) -> Result<WeeklyReviewDraft, ProcessingError> {
    if entries.is_empty() {
        return Err(ProcessingError::Failed);
    }

    let deadline = Instant::now() + Duration::from_millis(settings.process_timeout_ms);
    let mut messages = vec![
        json!({ "role": "system", "content": WEEKLY_REVIEW_SYSTEM_PROMPT }),
        json!({
            "role": "user",
            "content": build_weekly_review_user_prompt(week_start, week_end, entries)
        }),
    ];

    let first_content = complete_chat(
        client,
        settings,
        &messages,
        deadline,
        "weekly_review",
        weekly_review_json_schema(),
    )
    .await?;
    match parse_and_validate_weekly_review(&first_content) {
        Ok(draft) => Ok(draft),
        Err(first_err) => {
            warn!("Weekly Review failed validation; retrying with repair prompt: {first_err}");
            messages.push(json!({ "role": "assistant", "content": first_content }));
            messages.push(json!({
                "role": "user",
                "content": build_weekly_review_repair_prompt(&first_err)
            }));

            let repaired_content = complete_chat(
                client,
                settings,
                &messages,
                deadline,
                "weekly_review",
                weekly_review_json_schema(),
            )
            .await?;
            parse_and_validate_weekly_review(&repaired_content).map_err(|repair_err| {
                error!("Weekly Review still invalid after repair attempt: {repair_err}");
                ProcessingError::Failed
            })
        }
    }
}

fn build_weekly_review_user_prompt(
    week_start: NaiveDate,
    week_end: NaiveDate,
    entries: &[(NaiveDate, Entry)],
) -> String {
    let mut lines = vec![
        format!(
            "Week (Monday–Sunday Journal Days): {} to {}",
            week_start.format("%Y-%m-%d"),
            week_end.format("%Y-%m-%d")
        ),
        format!("Total Entries: {}", entries.len()),
        String::new(),
        "Entries in chronological order:".to_string(),
    ];
    for (journal_day, entry) in entries {
        lines.push(format!(
            "- Journal Day: {} ({})",
            journal_day.format("%Y-%m-%d"),
            journal_day.format("%A")
        ));
        lines.push(format!("  Title: {}", entry.title));
        let mood_str = serde_json::to_value(entry.mood)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| "neutral".to_string());
        lines.push(format!("  Mood: {mood_str}"));
        lines.push(format!("  Tags: {}", entry.tags.join(", ")));
        if let Some(ref prompt) = entry.prompt {
            lines.push(format!("  Prompt: {prompt}"));
        }
        lines.push(format!("  Summary: {}", entry.summary));
        if !entry.action_items.is_empty() {
            lines.push(format!("  Action items: {}", entry.action_items.join("; ")));
        }
    }
    lines.join("\n")
}

fn build_weekly_review_repair_prompt(error_summary: &str) -> String {
    format!(
        "That response was not a valid Weekly Review. Error:\n{error_summary}\n\n\
        Respond again with ONLY the corrected JSON object, with exactly the \
        fields title, overview, themes (1-{MAX_WEEKLY_REVIEW_ITEMS} non-blank items), \
        highlights, open_threads."
    )
}

fn weekly_review_json_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "title": { "type": "string", "minLength": 1 },
            "overview": { "type": "string", "minLength": 1 },
            "themes": {
                "type": "array",
                "items": { "type": "string", "minLength": 1 },
                "minItems": 1,
                "maxItems": MAX_WEEKLY_REVIEW_ITEMS
            },
            "highlights": {
                "type": "array",
                "items": { "type": "string", "minLength": 1 },
                "maxItems": MAX_WEEKLY_REVIEW_ITEMS
            },
            "open_threads": {
                "type": "array",
                "items": { "type": "string", "minLength": 1 },
                "maxItems": MAX_WEEKLY_REVIEW_ITEMS
            }
        },
        "required": ["title", "overview", "themes", "highlights", "open_threads"]
    })
}

fn build_user_prompt(transcript: &str, existing_tags: &[String], prompt: Option<&str>) -> String {
    let mut parts = Vec::new();
    if !existing_tags.is_empty() {
        parts.push(format!(
            "Prefer these existing tags where they fit: {}",
            existing_tags.join(", ")
        ));
    }
    if let Some(p) = prompt.map(str::trim).filter(|s| !s.is_empty()) {
        parts.push(format!("Prompt (context only): \"{p}\""));
    }
    parts.push(format!("Transcript: \"{transcript}\""));
    parts.join("\n\n")
}

fn build_repair_prompt(error_summary: &str) -> String {
    format!(
        "That response was not a valid draft. Error:\n{error_summary}\n\n\
        Respond again with ONLY the corrected JSON object, with exactly the \
        fields title, summary, mood (one of [grateful, excited, hopeful, reflective, \
        neutral, anxious, frustrated, sad]), tags, action_items."
    )
}

fn draft_json_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "title": { "type": "string", "minLength": 1 },
            "summary": { "type": "string", "minLength": 1 },
            "mood": {
                "type": "string",
                "enum": [
                    "grateful",
                    "excited",
                    "hopeful",
                    "reflective",
                    "neutral",
                    "anxious",
                    "frustrated",
                    "sad"
                ]
            },
            "tags": {
                "type": "array",
                "items": { "type": "string" },
                "minItems": 3,
                "maxItems": 5
            },
            "action_items": {
                "type": "array",
                "items": { "type": "string" }
            }
        },
        "required": ["title", "summary", "mood", "tags", "action_items"]
    })
}

async fn complete_chat(
    client: &reqwest::Client,
    settings: &Settings,
    messages: &[Value],
    deadline: Instant,
    schema_name: &str,
    schema: Value,
) -> Result<String, ProcessingError> {
    let now = Instant::now();
    if now >= deadline {
        return Err(ProcessingError::Timeout);
    }
    let remaining = deadline.saturating_duration_since(now);

    let mut body = json!({
        "messages": messages,
        "temperature": settings.llama_temperature,
        "response_format": {
            "type": "json_schema",
            "json_schema": {
                "name": schema_name,
                "strict": true,
                "schema": schema
            }
        }
    });
    if !settings.llama_model.trim().is_empty()
        && let Some(obj) = body.as_object_mut()
    {
        obj.insert("model".to_string(), json!(settings.llama_model.trim()));
    }

    let url = format!(
        "{}/v1/chat/completions",
        settings.llama_server_url.trim_end_matches('/')
    );

    let response = client
        .post(&url)
        .json(&body)
        .timeout(remaining)
        .send()
        .await
        .map_err(|err| {
            if err.is_timeout() {
                warn!("llama-server timed out at {url}");
                ProcessingError::Timeout
            } else {
                warn!("llama-server unreachable at {url}: {err}");
                ProcessingError::Unavailable
            }
        })?;

    if !response.status().is_success() {
        error!("llama-server returned HTTP {}", response.status());
        return Err(ProcessingError::Unavailable);
    }

    let completion: ChatCompletionResponse = response.json().await.map_err(|err| {
        if err.is_timeout() {
            warn!("llama-server response body timed out at {url}");
            ProcessingError::Timeout
        } else {
            error!("llama-server returned unexpected JSON shape: {err}");
            ProcessingError::Failed
        }
    })?;

    completion
        .choices
        .into_iter()
        .next()
        .and_then(|c| c.message.content)
        .ok_or(ProcessingError::Failed)
}

fn parse_and_validate_draft(content: &str) -> Result<Draft, String> {
    let draft: Draft =
        serde_json::from_str(content).map_err(|err| format!("JSON parse error: {err}"))?;
    draft.validate_and_normalize().map_err(|fields| {
        fields
            .into_iter()
            .map(|f| format!("{}: {}", f.field, f.message))
            .collect::<Vec<_>>()
            .join("; ")
    })
}

fn parse_and_validate_weekly_review(content: &str) -> Result<WeeklyReviewDraft, String> {
    let draft: WeeklyReviewDraft =
        serde_json::from_str(content).map_err(|err| format!("JSON parse error: {err}"))?;
    draft.validate_and_normalize().map_err(|fields| {
        fields
            .into_iter()
            .map(|f| format!("{}: {}", f.field, f.message))
            .collect::<Vec<_>>()
            .join("; ")
    })
}
