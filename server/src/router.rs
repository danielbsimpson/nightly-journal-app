//! Axum HTTP router for the Voice Journal server.

use std::io;
use std::sync::{Arc, RwLock};

use axum::extract::DefaultBodyLimit;
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tracing::{error, info};
use uuid::Uuid;

use crate::config::Settings;
use crate::errors::{ApiError, FieldError};
use crate::index::EntryIndex;
use crate::journal::{
    delete_entry, initialize_journal_directories, journal_day_for, load_entry, save_entry,
    update_entry,
};
use crate::models::{
    Entry, EntryCreate, EntryDetail, EntryMetadata, EntryUpdate, MAX_QUERY_CHARS, MAX_TAG_CHARS,
    Mood,
};
use crate::prompts::DEFAULT_PROMPTS;
use crate::pwa::serve_pwa;

#[derive(Clone)]
pub struct AppState {
    pub settings: Settings,
    pub index: Arc<RwLock<EntryIndex>>,
}

#[derive(Serialize)]
struct TranscriptionHealth {
    ready: bool,
    device: Option<String>,
}

#[derive(Serialize)]
struct ProcessingHealth {
    ready: bool,
}

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
    transcription: TranscriptionHealth,
    processing: ProcessingHealth,
}

pub fn build_app(settings: Settings) -> io::Result<Router> {
    initialize_journal_directories(&settings.journals_dir)?;
    let mut index = EntryIndex::new();
    let count = index.rebuild(&settings.journals_dir);
    info!(
        "Indexed {} journal entries from {}.",
        count,
        settings.journals_dir.display()
    );

    let max_body = settings.max_json_body_bytes;
    let state = Arc::new(AppState {
        settings,
        index: Arc::new(RwLock::new(index)),
    });

    let router = Router::new()
        .route("/health", get(health))
        .route("/prompts", get(list_prompts))
        .route("/tags", get(list_tags))
        .route("/entries", get(list_entries).post(create_entry))
        .route(
            "/entries/{entry_id}",
            get(get_entry).patch(edit_entry).delete(remove_entry),
        )
        .fallback(serve_pwa)
        .layer(DefaultBodyLimit::max(max_body))
        .with_state(state);

    Ok(router)
}

fn map_json_rejection(rejection: JsonRejection) -> ApiError {
    match rejection {
        JsonRejection::JsonDataError(err) => {
            let msg = err.body_text();
            let field_msg = if msg.contains("unknown field") {
                "This field is not allowed."
            } else {
                "Invalid request field value."
            };
            ApiError::validation(vec![FieldError::new("request", field_msg)])
        }
        JsonRejection::JsonSyntaxError(_) => ApiError::validation(vec![FieldError::new(
            "request",
            "Request body must be valid JSON.",
        )]),
        JsonRejection::MissingJsonContentType(_) => ApiError::validation(vec![FieldError::new(
            "request",
            "Content-Type must be application/json.",
        )]),
        JsonRejection::BytesRejection(_) => ApiError::payload_too_large(),
        _ => ApiError::validation(vec![FieldError::new(
            "request",
            "The request body could not be parsed.",
        )]),
    }
}

fn map_uuid_path_rejection(_rejection: PathRejection) -> ApiError {
    ApiError::validation(vec![FieldError::new("entry_id", "Must be a valid UUID.")])
}

async fn health() -> Json<HealthResponse> {
    let transcription_ready = false;
    let processing_ready = false;
    let status = if transcription_ready && processing_ready {
        "ready"
    } else {
        "degraded"
    };
    Json(HealthResponse {
        status,
        transcription: TranscriptionHealth {
            ready: transcription_ready,
            device: None,
        },
        processing: ProcessingHealth {
            ready: processing_ready,
        },
    })
}

async fn list_prompts() -> Json<&'static [&'static str]> {
    Json(DEFAULT_PROMPTS)
}

#[derive(Debug, Deserialize)]
struct ListEntriesQuery {
    q: Option<String>,
    mood: Option<String>,
    tag: Option<String>,
}

async fn list_entries(
    State(state): State<Arc<AppState>>,
    query: Result<Query<ListEntriesQuery>, QueryRejection>,
) -> Result<Json<Vec<EntryMetadata>>, ApiError> {
    let Query(params) = query.map_err(|_| {
        ApiError::validation(vec![FieldError::new(
            "query",
            "Invalid query parameters.",
        )])
    })?;

    let mut errors = Vec::new();
    if let Some(ref q) = params.q
        && q.chars().count() > MAX_QUERY_CHARS
    {
        errors.push(FieldError::new(
            "q",
            format!("Must be at most {MAX_QUERY_CHARS} characters."),
        ));
    }
    if let Some(ref tag) = params.tag
        && tag.chars().count() > MAX_TAG_CHARS
    {
        errors.push(FieldError::new(
            "tag",
            format!("Must be at most {MAX_TAG_CHARS} characters."),
        ));
    }
    let parsed_mood = match params.mood.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => match Mood::parse_str(raw) {
            Some(m) => Some(m),
            None => {
                errors.push(FieldError::new(
                    "mood",
                    "Must be one of grateful, excited, hopeful, reflective, neutral, anxious, frustrated, sad.",
                ));
                None
            }
        },
        None => None,
    };

    if !errors.is_empty() {
        return Err(ApiError::validation(errors));
    }

    let entries = state
        .index
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .list_entries(
            state.settings.day_boundary_hour,
            params.q.as_deref(),
            parsed_mood,
            params.tag.as_deref(),
        );

    Ok(Json(entries))
}

async fn list_tags(State(state): State<Arc<AppState>>) -> Json<Vec<String>> {
    let tags = state
        .index
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .list_tags();
    Json(tags)
}

async fn create_entry(
    State(state): State<Arc<AppState>>,
    payload: Result<Json<EntryCreate>, JsonRejection>,
) -> Result<(StatusCode, Json<Entry>), ApiError> {
    let Json(body) = payload.map_err(map_json_rejection)?;
    let entry = body
        .into_entry(Utc::now())
        .map_err(ApiError::validation)?;

    save_entry(&entry, &state.settings.journals_dir).map_err(|err| {
        error!("Could not save Entry {}: {}", entry.id, err);
        ApiError::internal("The Entry could not be saved to the journal.")
    })?;

    state
        .index
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .upsert(&entry);

    Ok((StatusCode::CREATED, Json(entry)))
}

async fn get_entry(
    State(state): State<Arc<AppState>>,
    entry_id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<EntryDetail>, ApiError> {
    let Path(entry_id) = entry_id.map_err(map_uuid_path_rejection)?;
    let entry = load_entry(entry_id, &state.settings.journals_dir)
        .ok_or_else(|| ApiError::not_found("Entry not found."))?;
    let journal_day = journal_day_for(entry.created_at, state.settings.day_boundary_hour);
    Ok(Json(EntryDetail::from_entry(entry, journal_day)))
}

async fn edit_entry(
    State(state): State<Arc<AppState>>,
    entry_id: Result<Path<Uuid>, PathRejection>,
    payload: Result<Json<EntryUpdate>, JsonRejection>,
) -> Result<Json<EntryDetail>, ApiError> {
    let Path(entry_id) = entry_id.map_err(map_uuid_path_rejection)?;
    let Json(body) = payload.map_err(map_json_rejection)?;
    let validated = body.validate().map_err(ApiError::validation)?;

    let updated = update_entry(entry_id, validated, &state.settings.journals_dir)
        .map_err(|err| {
            error!("Could not update Entry {}: {}", entry_id, err);
            ApiError::internal("The Entry could not be updated in the journal.")
        })?
        .ok_or_else(|| ApiError::not_found("Entry not found."))?;

    state
        .index
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .upsert(&updated);

    let journal_day = journal_day_for(updated.created_at, state.settings.day_boundary_hour);
    Ok(Json(EntryDetail::from_entry(updated, journal_day)))
}

#[derive(Serialize)]
struct DeleteEntryResponse {
    id: String,
    status: &'static str,
}

async fn remove_entry(
    State(state): State<Arc<AppState>>,
    entry_id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<DeleteEntryResponse>, ApiError> {
    let Path(entry_id) = entry_id.map_err(map_uuid_path_rejection)?;
    let trashed = delete_entry(entry_id, &state.settings.journals_dir)
        .map_err(|err| {
            error!("Could not delete Entry {}: {}", entry_id, err);
            ApiError::internal("The Entry could not be moved to the journal trash.")
        })?;

    if trashed.is_none() {
        return Err(ApiError::not_found("Entry not found."));
    }

    state
        .index
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .remove(entry_id);

    Ok(Json(DeleteEntryResponse {
        id: entry_id.to_string(),
        status: "deleted",
    }))
}
