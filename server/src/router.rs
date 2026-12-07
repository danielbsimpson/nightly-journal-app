//! Axum HTTP router for the Voice Journal server.

use std::io;
use std::sync::{Arc, RwLock};

use axum::extract::DefaultBodyLimit;
use axum::extract::multipart::{Multipart, MultipartRejection};
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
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
use crate::llm::process_transcript;
use crate::models::{
    Draft, Entry, EntryCreate, EntryDetail, EntryMetadata, EntryUpdate, Insights,
    MAX_EXISTING_TAGS, MAX_QUERY_CHARS, MAX_TAG_CHARS, Mood, ProcessRequest,
    TranscriptionResponse,
};
use crate::prompts::DEFAULT_PROMPTS;
use crate::pwa::serve_pwa;
use crate::sidecar::SidecarSupervisor;
use crate::stt::transcribe_recording;

pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

#[derive(Clone)]
pub struct AppState {
    pub settings: Settings,
    pub index: Arc<RwLock<EntryIndex>>,
    pub supervisor: Arc<SidecarSupervisor>,
    pub http_client: reqwest::Client,
    pub clock: Clock,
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
    let (router, _supervisor) = build_app_with_supervisor(settings)?;
    Ok(router)
}

pub fn build_app_with_clock(settings: Settings, clock: Clock) -> io::Result<Router> {
    let (router, _supervisor) = build_app_with_supervisor_and_clock(settings, clock)?;
    Ok(router)
}

pub fn build_app_with_supervisor(
    settings: Settings,
) -> io::Result<(Router, Arc<SidecarSupervisor>)> {
    build_app_with_supervisor_and_clock(settings, Arc::new(Utc::now))
}

pub fn build_app_with_supervisor_and_clock(
    settings: Settings,
    clock: Clock,
) -> io::Result<(Router, Arc<SidecarSupervisor>)> {
    initialize_journal_directories(&settings.journals_dir)?;
    let mut index = EntryIndex::new();
    let count = index.rebuild(&settings.journals_dir);
    info!(
        "Indexed {} journal entries from {}.",
        count,
        settings.journals_dir.display()
    );

    let max_body = settings.max_json_body_bytes;
    let max_upload_body = settings.max_recording_upload_bytes.saturating_add(64 * 1024);
    let supervisor = Arc::new(SidecarSupervisor::from_settings(&settings));
    let http_client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());

    let state = Arc::new(AppState {
        settings,
        index: Arc::new(RwLock::new(index)),
        supervisor: Arc::clone(&supervisor),
        http_client,
        clock,
    });

    let router = Router::new()
        .route("/health", get(health))
        .route("/prompts", get(list_prompts))
        .route("/tags", get(list_tags))
        .route("/insights", get(get_insights))
        .route(
            "/transcribe",
            post(transcribe).layer(DefaultBodyLimit::max(max_upload_body)),
        )
        .route("/process", post(process))
        .route("/entries", get(list_entries).post(create_entry))
        .route(
            "/entries/{entry_id}",
            get(get_entry).patch(edit_entry).delete(remove_entry),
        )
        .route("/entries/{entry_id}/reprocess", post(reprocess_entry))
        .fallback(serve_pwa)
        .layer(DefaultBodyLimit::max(max_body))
        .with_state(state);

    Ok((router, supervisor))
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

async fn health(State(state): State<Arc<AppState>>) -> Json<HealthResponse> {
    let readiness = state.supervisor.probe_readiness().await;
    let status = if readiness.transcription && readiness.processing {
        "ready"
    } else {
        "degraded"
    };
    let device = if readiness.transcription {
        Some(state.settings.whisper_device.clone())
    } else {
        None
    };
    Json(HealthResponse {
        status,
        transcription: TranscriptionHealth {
            ready: readiness.transcription,
            device,
        },
        processing: ProcessingHealth {
            ready: readiness.processing,
        },
    })
}

fn map_multipart_err(err: axum::extract::multipart::MultipartError, fallback_msg: &str) -> ApiError {
    if err.status() == StatusCode::PAYLOAD_TOO_LARGE {
        ApiError::payload_too_large_with_message(
            "The uploaded recording exceeds the maximum allowed file size.",
        )
    } else {
        ApiError::validation(vec![FieldError::new("audio", fallback_msg)])
    }
}

async fn transcribe(
    State(state): State<Arc<AppState>>,
    multipart: Result<Multipart, MultipartRejection>,
) -> Result<Json<TranscriptionResponse>, ApiError> {
    let mut multipart = multipart.map_err(|_| {
        ApiError::validation(vec![FieldError::new(
            "audio",
            "Request must be multipart/form-data with a recording file.",
        )])
    })?;

    let max_bytes = state.settings.max_recording_upload_bytes;
    let mut recording_bytes: Option<Vec<u8>> = None;
    let mut filename: Option<String> = None;
    let mut content_type: Option<String> = None;

    while let Some(mut field) = multipart
        .next_field()
        .await
        .map_err(|err| map_multipart_err(err, "Could not read multipart recording upload."))?
    {
        if field.name() != Some("audio") {
            continue;
        }
        filename = field.file_name().map(str::to_string);
        content_type = field.content_type().map(str::to_string);

        let mut buf = Vec::new();
        while let Some(chunk) = field
            .chunk()
            .await
            .map_err(|err| map_multipart_err(err, "Could not read uploaded recording stream."))?
        {
            if buf.len().saturating_add(chunk.len()) > max_bytes {
                return Err(ApiError::payload_too_large_with_message(
                    "The uploaded recording exceeds the maximum allowed file size.",
                ));
            }
            buf.extend_from_slice(&chunk);
        }
        recording_bytes = Some(buf);
        break;
    }

    let bytes = recording_bytes.ok_or_else(|| {
        ApiError::validation(vec![FieldError::new(
            "audio",
            "This field is required.",
        )])
    })?;

    let result = transcribe_recording(
        &state.http_client,
        &state.settings,
        bytes,
        filename.as_deref(),
        content_type.as_deref(),
    )
    .await
    .map_err(ApiError::from)?;

    Ok(Json(result))
}

async fn process(
    State(state): State<Arc<AppState>>,
    payload: Result<Json<ProcessRequest>, JsonRejection>,
) -> Result<Json<Draft>, ApiError> {
    let Json(body) = payload.map_err(map_json_rejection)?;
    let validated = body.validate().map_err(ApiError::validation)?;

    let draft = process_transcript(
        &state.http_client,
        &state.settings,
        &validated.transcript,
        &validated.existing_tags,
        validated.prompt.as_deref(),
    )
    .await
    .map_err(ApiError::from)?;

    Ok(Json(draft))
}

async fn reprocess_entry(
    State(state): State<Arc<AppState>>,
    entry_id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<Draft>, ApiError> {
    let Path(entry_id) = entry_id.map_err(map_uuid_path_rejection)?;
    let entry = load_entry(entry_id, &state.settings.journals_dir)
        .ok_or_else(|| ApiError::not_found("Entry not found."))?;

    let mut existing_tags = state
        .index
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .list_tags();
    existing_tags.truncate(MAX_EXISTING_TAGS);

    let draft = process_transcript(
        &state.http_client,
        &state.settings,
        &entry.raw_transcript,
        &existing_tags,
        entry.prompt.as_deref(),
    )
    .await
    .map_err(ApiError::from)?;

    Ok(Json(draft))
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

async fn get_insights(State(state): State<Arc<AppState>>) -> Json<Insights> {
    let now = (state.clock)();
    let insights = state
        .index
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .insights(state.settings.day_boundary_hour, now);
    Json(insights)
}

async fn create_entry(
    State(state): State<Arc<AppState>>,
    payload: Result<Json<EntryCreate>, JsonRejection>,
) -> Result<(StatusCode, Json<Entry>), ApiError> {
    let Json(body) = payload.map_err(map_json_rejection)?;
    let entry = body
        .into_entry((state.clock)())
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
