//! Axum HTTP router for the Voice Journal server.

use std::io;
use std::sync::{Arc, RwLock};

use axum::body::Body;
use axum::extract::DefaultBodyLimit;
use axum::extract::multipart::{Multipart, MultipartRejection};
use axum::extract::rejection::{JsonRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Datelike, NaiveDate, Utc, Weekday};
use serde::{Deserialize, Serialize};
use tracing::{error, info};
use uuid::Uuid;

use crate::admin::serve_admin_ui;
use crate::auth::{
    BearerHeader, DeviceAuthStore, PairedDeviceSummary, PairingError, build_session_cookie_header,
    extract_bearer_header, extract_session_cookie, is_loopback_origin, is_loopback_request,
};
use crate::config::Settings;
use crate::errors::{ApiError, FieldError};
use crate::export::{
    ExportFormat, SingleEntryExportFormat, entry_export_filename, render_entry_json,
    render_entry_markdown, render_entry_pdf, render_entry_text, render_json_export,
    render_markdown_export, render_markdown_zip_export,
};
use crate::index::EntryIndex;
use crate::journal::{
    delete_entry_with_key, initialize_journal_directories, journal_day_for,
    load_all_entries_with_key, load_entry_with_key, save_entry_with_key, update_entry_with_key,
};
use crate::llm::process_transcript;
use crate::models::{
    Draft, Entry, EntryCreate, EntryDetail, EntryMetadata, EntryUpdate, Insights,
    MAX_EXISTING_TAGS, MAX_QUERY_CHARS, MAX_TAG_CHARS, Mood, ProcessRequest,
    TranscriptionResponse, WeeklyReview, WeeklyReviewListResponse,
    WeeklyReviewRegenerateRequest, WeeklyReviewSettings, WeeklyReviewSettingsRequest,
    WeeklyReviewSyncResponse,
};
use crate::prompts::DEFAULT_PROMPTS;
use crate::pwa::serve_pwa;
use crate::sidecar::SidecarSupervisor;
use crate::stt::transcribe_recording;
use crate::tls::TlsMaterial;
use crate::vault::{JournalVault, VaultError, VaultKey, VaultStatus};
use crate::weekly_reviews::{
    RegenerateError, delete_review_with_key as delete_weekly_review,
    is_enabled as is_weekly_reviews_enabled, list_reviews_with_key as list_weekly_reviews,
    load_review_with_key as load_weekly_review, mark_week_outdated_with_key,
    regenerate_review_with_key as regenerate_weekly_review,
    set_enabled as set_weekly_reviews_enabled, sync_completed_weeks_with_key, week_start_for,
};

pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

#[derive(Clone)]
pub struct AppState {
    pub settings: Settings,
    pub index: Arc<RwLock<EntryIndex>>,
    pub supervisor: Arc<SidecarSupervisor>,
    pub http_client: reqwest::Client,
    pub clock: Clock,
    pub tls: Arc<RwLock<Option<Arc<TlsMaterial>>>>,
    pub auth: Arc<DeviceAuthStore>,
    pub vault: Arc<JournalVault>,
}

impl AppState {
    /// Immediately lock an unlocked encrypted journal, zeroizing the RAM key and
    /// wiping the in-memory search index (ADR-0005). Returns `true` if the vault
    /// transitioned from unlocked to locked.
    pub fn lock_journal(&self) -> bool {
        if self.vault.lock() {
            clear_index(self);
            true
        } else {
            false
        }
    }

    /// Snapshot vault status while enforcing idle auto-lock index clearing.
    pub fn vault_status_checked(&self) -> VaultStatus {
        let (status, auto_locked) = self.vault.status((self.clock)());
        if auto_locked {
            clear_index(self);
        }
        status
    }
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
    build_app_with_supervisor_clock_and_tls(settings, Arc::new(Utc::now), None)
}

pub fn build_app_with_supervisor_and_tls(
    settings: Settings,
    tls: Option<Arc<TlsMaterial>>,
) -> io::Result<(Router, Arc<SidecarSupervisor>)> {
    build_app_with_supervisor_clock_and_tls(settings, Arc::new(Utc::now), tls)
}

pub fn build_app_with_supervisor_and_clock(
    settings: Settings,
    clock: Clock,
) -> io::Result<(Router, Arc<SidecarSupervisor>)> {
    build_app_with_supervisor_clock_and_tls(settings, clock, None)
}

pub fn build_app_with_supervisor_clock_and_tls(
    settings: Settings,
    clock: Clock,
    tls: Option<Arc<TlsMaterial>>,
) -> io::Result<(Router, Arc<SidecarSupervisor>)> {
    let (router, state) = build_app_with_state_clock_and_tls(settings, clock, tls)?;
    let supervisor = Arc::clone(&state.supervisor);
    Ok((router, supervisor))
}

pub fn build_app_with_state_and_tls(
    settings: Settings,
    tls: Option<Arc<TlsMaterial>>,
) -> io::Result<(Router, Arc<AppState>)> {
    build_app_with_state_clock_and_tls(settings, Arc::new(Utc::now), tls)
}

pub fn build_app_with_state_clock_and_tls(
    settings: Settings,
    clock: Clock,
    tls: Option<Arc<TlsMaterial>>,
) -> io::Result<(Router, Arc<AppState>)> {
    initialize_journal_directories(&settings.journals_dir)?;
    crate::backup::recover(&settings.journals_dir)?;
    let vault = Arc::new(JournalVault::load(
        &settings.journals_dir,
        settings.idle_lock_secs,
    )?);

    let mut index = EntryIndex::new();
    if vault.is_enabled() {
        info!(
            "Encryption enabled for {}; starting locked with an empty in-memory index.",
            settings.journals_dir.display()
        );
    } else {
        let count = index.rebuild(&settings.journals_dir);
        info!(
            "Indexed {} journal entries from {}.",
            count,
            settings.journals_dir.display()
        );
    }

    let max_body = settings.max_json_body_bytes;
    let max_upload_body = settings.max_recording_upload_bytes.saturating_add(64 * 1024);
    let supervisor = Arc::new(SidecarSupervisor::from_settings(&settings));
    let auth = Arc::new(DeviceAuthStore::load_or_create(
        &settings.journals_dir.join(".auth"),
    )?);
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
        tls: Arc::new(RwLock::new(tls)),
        auth,
        vault,
    });

    // Background idle & sleep/wake monitor: proactively zeroes the RAM key and wipes
    // EntryIndex on inactivity or system sleep/wake wall-clock jumps (ADR-0005).
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        let weak_state = Arc::downgrade(&state);
        handle.spawn(async move {
            let mut interval = tokio::time::interval(std::time::Duration::from_secs(1));
            let mut last_wall = Utc::now();
            loop {
                interval.tick().await;
                let Some(state) = weak_state.upgrade() else {
                    break;
                };
                let current_wall = Utc::now();
                let wall_jump_secs = (current_wall - last_wall).num_seconds();
                last_wall = current_wall;

                if wall_jump_secs > 30 && state.vault.lock() {
                    clear_index(&state);
                    info!("System sleep/wake detected; locked journal and cleared in-memory index.");
                    continue;
                }

                if state.vault.check_idle_lock((state.clock)()) {
                    clear_index(&state);
                    info!("Journal auto-locked due to inactivity; cleared in-memory index.");
                }
            }
        });
    }

    let gate = Arc::new(tokio::sync::RwLock::new(()));
    let shared = middleware::from_fn_with_state(gate.clone(), shared_access);
    let exclusive = middleware::from_fn_with_state(gate, exclusive_access);
    let protected_api = Router::new()
        .route("/trash", get(list_trash))
        .route("/prompts", get(list_prompts))
        .route("/tags", get(list_tags))
        .route("/insights", get(get_insights))
        .route(
            "/weekly-reviews/settings",
            get(get_weekly_reviews_settings).put(update_weekly_reviews_settings),
        )
        .route("/weekly-reviews", get(get_weekly_reviews))
        .route("/weekly-reviews/sync", post(sync_weekly_reviews))
        .route(
            "/weekly-reviews/{week_start}/regenerate",
            post(regenerate_weekly_review_handler),
        )
        .route(
            "/weekly-reviews/{week_start}",
            delete(remove_weekly_review),
        )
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
        .route_layer(shared.clone())
        .route("/trash/{entry_id}/restore", post(restore_entry).layer(exclusive.clone()))
        .route_layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            require_unlocked_middleware,
        ))
        .route_layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            require_auth_middleware,
        ));

    let vault_routes = Router::new()
        .route("/vault/status", get(get_vault_status))
        .route("/vault/unlock", post(unlock_vault).layer(shared.clone()))
        .route("/vault/lock", post(lock_vault))
        .route_layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            require_auth_middleware,
        ));

    let export_routes = Router::new()
        .route("/export", get(export_journal))
        .route("/entries/{entry_id}/export", get(export_single_entry))
        .route_layer(shared.clone())
        .route_layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            require_unlocked_middleware,
        ))
        .route_layer(middleware::from_fn(require_localhost_middleware));

    let admin_routes = Router::new()
        .route("/admin", get(serve_admin_ui))
        .route("/admin/", get(serve_admin_ui))
        .route(
            "/admin/api/import",
            post(import_backup)
                .route_layer(exclusive.clone())
                .layer(DefaultBodyLimit::max(128 * 1024 * 1024)),
        )
        .route("/admin/api/status", get(admin_status))
        .route("/admin/api/pairing-tokens", post(admin_create_pairing_token))
        .route("/admin/api/devices", get(admin_list_devices))
        .route(
            "/admin/api/devices/{device_id}",
            delete(admin_revoke_device),
        )
        .route(
            "/admin/api/devices/{device_id}/revoke",
            post(admin_revoke_device),
        )
        .route(
            "/admin/api/encryption/enable",
            post(admin_enable_encryption).layer(exclusive),
        )
        .route("/admin/api/encryption/unlock", post(unlock_vault).layer(shared.clone()))
        .route("/admin/api/encryption/lock", post(lock_vault))
        .route(
            "/admin/api/encryption/settings",
            put(admin_update_encryption_settings),
        )
        .route_layer(middleware::from_fn(require_localhost_middleware));

    let router = Router::new()
        .route("/health", get(health))
        .route("/setup/ca.mobileconfig", get(download_ca_mobileconfig))
        .route("/setup/ca.crt", get(download_ca_cert))
        .route("/auth/pair", post(pair_device))
        .route("/auth/session", get(get_auth_session))
        .merge(vault_routes)
        .merge(protected_api)
        .merge(export_routes)
        .merge(admin_routes)
        .fallback(serve_pwa)
        .layer(middleware::from_fn(cors_middleware))
        .layer(DefaultBodyLimit::max(max_body))
        .with_state(Arc::clone(&state));

    Ok((router, state))
}

// A bulk publication must be invisible to readers and other writers until complete.
type JournalGate = Arc<tokio::sync::RwLock<()>>;

async fn shared_access(State(gate): State<JournalGate>, req: Request, next: Next) -> Response {
    let _guard = gate.read().await;
    next.run(req).await
}

async fn exclusive_access(State(gate): State<JournalGate>, req: Request, next: Next) -> Response {
    let _guard = gate.write().await;
    next.run(req).await
}

async fn import_backup(
    State(state): State<Arc<AppState>>,
    payload: Result<Json<crate::backup::Request>, JsonRejection>,
) -> Result<Json<crate::backup::Report>, ApiError> {
    let Json(request) = payload.map_err(map_json_rejection)?;
    let key = resolve_vault_key(&state)?;
    let report = crate::backup::import(
        request,
        &state.settings.journals_dir,
        key.as_ref(),
        state.settings.day_boundary_hour,
        (state.clock)(),
    )?;
    if report.applied > 0 {
        let mut index = state.index.write().unwrap_or_else(|e| e.into_inner());
        if !state.vault.status((state.clock)()).0.locked {
            index.rebuild_with_key(&state.settings.journals_dir, key.as_ref());
        } else {
            index.clear();
        }
    }
    Ok(Json(report))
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

fn map_week_start_path_rejection(_rejection: PathRejection) -> ApiError {
    ApiError::validation(vec![FieldError::new(
        "week_start",
        "Must be a valid Monday date in YYYY-MM-DD format.",
    )])
}

fn validate_monday_week_start(week_start: NaiveDate) -> Result<(), ApiError> {
    if week_start.weekday() != Weekday::Mon {
        return Err(ApiError::validation(vec![FieldError::new(
            "week_start",
            "week_start must be a Monday.",
        )]));
    }
    Ok(())
}

fn mark_entry_week_outdated(state: &AppState, entry: &Entry, key: Option<&VaultKey>) {
    let day = journal_day_for(entry.created_at, state.settings.day_boundary_hour);
    let week_start = week_start_for(day);
    mark_week_outdated_with_key(&state.settings.journals_dir, week_start, (state.clock)(), key);
}

fn clear_index(state: &AppState) {
    state
        .index
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

fn resolve_vault_key(state: &AppState) -> Result<Option<VaultKey>, ApiError> {
    match state.vault.active_key((state.clock)()) {
        Ok(key) => Ok(key),
        Err(VaultError::AutoLocked) => {
            clear_index(state);
            Err(ApiError::locked(
                "Journal auto-locked due to inactivity. Unlock with your passphrase to continue.",
            ))
        }
        Err(VaultError::Locked) => {
            let mut idx = state.index.write().unwrap_or_else(|e| e.into_inner());
            if !idx.is_empty() {
                idx.clear();
            }
            Err(ApiError::locked(
                "Journal is locked. Unlock with your passphrase to continue.",
            ))
        }
        Err(err) => {
            error!("Unexpected vault error: {err}");
            Err(ApiError::internal("Could not access journal vault."))
        }
    }
}

async fn require_unlocked_middleware(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Response {
    match resolve_vault_key(&state) {
        Ok(_) => next.run(req).await,
        Err(err) => err.into_response(),
    }
}

fn resolve_tls_material(state: &AppState) -> Result<Arc<TlsMaterial>, ApiError> {
    if let Some(existing) = state.tls.read().unwrap_or_else(|e| e.into_inner()).clone() {
        return Ok(existing);
    }

    let loaded = Arc::new(
        TlsMaterial::load_or_generate(&state.settings.tls_cert_dir, &state.settings.mdns_hostname)
            .map_err(|err| {
                error!("Could not load or generate local Root CA material: {err}");
                ApiError::internal("Local Root CA certificate is unavailable.")
            })?,
    );

    let mut guard = state.tls.write().unwrap_or_else(|e| e.into_inner());
    if let Some(existing) = guard.clone() {
        return Ok(existing);
    }
    *guard = Some(Arc::clone(&loaded));
    Ok(loaded)
}

async fn download_ca_mobileconfig(
    State(state): State<Arc<AppState>>,
) -> Result<Response, ApiError> {
    let tls = resolve_tls_material(&state)?;
    let profile = tls.ios_mobileconfig();
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/x-apple-aspen-config")
        .header(
            header::CONTENT_DISPOSITION,
            "attachment; filename=\"nightly-journal-ca.mobileconfig\"",
        )
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(profile))
        .map_err(|_| ApiError::internal("Could not build CA profile response."))
}

async fn download_ca_cert(State(state): State<Arc<AppState>>) -> Result<Response, ApiError> {
    let tls = resolve_tls_material(&state)?;
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/x-x509-ca-cert")
        .header(
            header::CONTENT_DISPOSITION,
            "attachment; filename=\"nightly-journal-ca.crt\"",
        )
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(tls.ca_cert_pem().to_string()))
        .map_err(|_| ApiError::internal("Could not build CA certificate response."))
}

fn is_allowed_cors_origin(origin: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(origin) else {
        return false;
    };
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return false;
    }
    let Some(raw_host) = parsed.host_str() else {
        return false;
    };
    let unbracketed = raw_host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(raw_host);

    if let Ok(ip) = unbracketed.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => {
                let octets = v4.octets();
                v4.is_loopback()
                    || v4.is_private()
                    // Tailscale CGNAT range 100.64.0.0/10
                    || (octets[0] == 100 && (octets[1] & 0b1100_0000) == 64)
            }
            std::net::IpAddr::V6(v6) => v6.is_loopback(),
        };
    }

    let domain = unbracketed.trim_end_matches('.').to_ascii_lowercase();
    domain == "localhost" || domain.ends_with(".local") || domain.ends_with(".ts.net")
}

fn attach_cors_headers(headers: &mut axum::http::HeaderMap, origin_val: HeaderValue) {
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin_val);
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
        HeaderValue::from_static("true"),
    );
    headers.insert(header::VARY, HeaderValue::from_static("Origin"));
}

async fn cors_middleware(req: Request, next: Next) -> Response {
    let is_admin_path = req.uri().path() == "/admin" || req.uri().path().starts_with("/admin/");
    let allowed_origin = if is_admin_path {
        None
    } else {
        req.headers()
            .get(header::ORIGIN)
            .filter(|val| val.to_str().is_ok_and(is_allowed_cors_origin))
            .cloned()
    };

    if req.method() == Method::OPTIONS {
        let mut resp = StatusCode::NO_CONTENT.into_response();
        if let Some(origin_val) = allowed_origin {
            let headers = resp.headers_mut();
            attach_cors_headers(headers, origin_val);
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_METHODS,
                HeaderValue::from_static("GET, POST, PUT, PATCH, DELETE, OPTIONS"),
            );
            headers.insert(
                header::ACCESS_CONTROL_ALLOW_HEADERS,
                HeaderValue::from_static("Content-Type, Authorization"),
            );
        }
        return resp;
    }

    let mut resp = next.run(req).await;
    if let Some(origin_val) = allowed_origin {
        attach_cors_headers(resp.headers_mut(), origin_val);
    }
    resp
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
    let key = resolve_vault_key(&state)?;
    let entry = load_entry_with_key(entry_id, &state.settings.journals_dir, key.as_ref())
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

async fn list_trash(
    State(state): State<Arc<AppState>>,
) -> Result<Json<Vec<EntryMetadata>>, ApiError> {
    let key = resolve_vault_key(&state)?;
    let mut trash = EntryIndex::new();
    trash.rebuild_with_key(&state.settings.journals_dir.join(".trash"), key.as_ref());
    Ok(Json(trash.list_entries(
        state.settings.day_boundary_hour,
        None,
        None,
        None,
    )))
}

async fn restore_entry(
    State(state): State<Arc<AppState>>,
    id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<Entry>, ApiError> {
    let Path(id) = id.map_err(map_uuid_path_rejection)?;
    let key = resolve_vault_key(&state)?;
    let entry = crate::journal::restore_entry(id, &state.settings.journals_dir, key.as_ref())
        .map_err(|err| match err.kind() {
            io::ErrorKind::AlreadyExists => ApiError::conflict("ENTRY_CONFLICT", "An Entry with this ID or filename already exists. The deleted Entry remains in Trash."),
            _ => ApiError::internal("Could not restore the Entry. Check the journal folder and try again."),
        })?.ok_or_else(|| ApiError::not_found("Entry not found in Trash."))?;
    {
        let mut index = state.index.write().unwrap_or_else(|e| e.into_inner());
        if state.vault.status((state.clock)()).0.locked {
            index.clear();
            return Err(ApiError::locked("Journal locked during restore. Unlock to see the restored Entry."));
        }
        index.upsert(&entry);
    }
    mark_entry_week_outdated(&state, &entry, key.as_ref());
    Ok(Json(entry))
}

async fn list_tags(State(state): State<Arc<AppState>>) -> Json<Vec<String>> {
    let tags = state
        .index
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .list_tags();
    Json(tags)
}

#[derive(Deserialize)]
struct InsightsQuery {
    start: Option<NaiveDate>,
    end: Option<NaiveDate>,
    days: Option<u32>,
}

async fn get_insights(
    State(state): State<Arc<AppState>>,
    query: Result<Query<InsightsQuery>, QueryRejection>,
) -> Result<Json<Insights>, ApiError> {
    let invalid = || {
        ApiError::validation(vec![FieldError::new(
            "range",
            "Choose a positive day count or an inclusive start and end date in order.",
        )])
    };
    let Query(params) = query.map_err(|_| invalid())?;
    let now = (state.clock)();
    let today = journal_day_for(now, state.settings.day_boundary_hour);
    let range = match (params.start, params.end, params.days) {
        (None, None, None) => NaiveDate::MIN..=NaiveDate::MAX,
        (Some(start), Some(end), None) if start <= end => start..=end,
        (None, None, Some(days)) if days > 0 => {
            today
                .checked_sub_days(chrono::Days::new(u64::from(days - 1)))
                .ok_or_else(invalid)?..=today
        }
        _ => return Err(invalid()),
    };
    let insights = state
        .index
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .insights(state.settings.day_boundary_hour, now, range);
    Ok(Json(insights))
}

async fn get_weekly_reviews_settings(
    State(state): State<Arc<AppState>>,
) -> Json<WeeklyReviewSettings> {
    let enabled = is_weekly_reviews_enabled(
        &state.settings.journals_dir,
        state.settings.weekly_reviews_enabled,
    );
    Json(WeeklyReviewSettings { enabled })
}

async fn update_weekly_reviews_settings(
    State(state): State<Arc<AppState>>,
    payload: Result<Json<WeeklyReviewSettingsRequest>, JsonRejection>,
) -> Result<Json<WeeklyReviewSettings>, ApiError> {
    let Json(body) = payload.map_err(map_json_rejection)?;
    let enabled = set_weekly_reviews_enabled(&state.settings.journals_dir, body.enabled)
        .map_err(|err| {
            error!("Could not save Weekly Reviews settings: {err}");
            ApiError::internal("Weekly Reviews settings could not be saved.")
        })?;
    Ok(Json(WeeklyReviewSettings { enabled }))
}

async fn get_weekly_reviews(
    State(state): State<Arc<AppState>>,
) -> Result<Json<WeeklyReviewListResponse>, ApiError> {
    let key = resolve_vault_key(&state)?;
    let enabled = is_weekly_reviews_enabled(
        &state.settings.journals_dir,
        state.settings.weekly_reviews_enabled,
    );
    if !enabled {
        return Ok(Json(WeeklyReviewListResponse {
            enabled: false,
            reviews: Vec::new(),
        }));
    }
    let entries = load_all_entries_with_key(&state.settings.journals_dir, key.as_ref());
    let reviews = list_weekly_reviews(
        &state.settings.journals_dir,
        &entries,
        state.settings.day_boundary_hour,
        (state.clock)(),
        key.as_ref(),
    );
    Ok(Json(WeeklyReviewListResponse {
        enabled: true,
        reviews,
    }))
}

async fn sync_weekly_reviews(
    State(state): State<Arc<AppState>>,
) -> Result<Json<WeeklyReviewSyncResponse>, ApiError> {
    let key = resolve_vault_key(&state)?;
    let entries = load_all_entries_with_key(&state.settings.journals_dir, key.as_ref());
    let result = sync_completed_weeks_with_key(
        &state.http_client,
        &state.settings,
        &entries,
        (state.clock)(),
        key.as_ref(),
    )
    .await;
    Ok(Json(result))
}

async fn regenerate_weekly_review_handler(
    State(state): State<Arc<AppState>>,
    week_start: Result<Path<NaiveDate>, PathRejection>,
    payload: Result<Json<WeeklyReviewRegenerateRequest>, JsonRejection>,
) -> Result<Json<WeeklyReview>, ApiError> {
    let Path(week_start) = week_start.map_err(map_week_start_path_rejection)?;
    let Json(body) = payload.map_err(map_json_rejection)?;
    let key = resolve_vault_key(&state)?;

    let enabled = is_weekly_reviews_enabled(
        &state.settings.journals_dir,
        state.settings.weekly_reviews_enabled,
    );
    if !enabled {
        return Err(ApiError::weekly_reviews_disabled());
    }
    validate_monday_week_start(week_start)?;
    if !body.confirmed {
        return Err(ApiError::confirmation_required(
            "Explicit confirmation is required before regenerating a Weekly Review.",
        ));
    }
    if load_weekly_review(&state.settings.journals_dir, week_start, key.as_ref()).is_none() {
        return Err(ApiError::not_found("Weekly Review not found."));
    }

    let entries = load_all_entries_with_key(&state.settings.journals_dir, key.as_ref());
    match regenerate_weekly_review(
        &state.http_client,
        &state.settings,
        week_start,
        &entries,
        (state.clock)(),
        key.as_ref(),
    )
    .await
    {
        Ok(review) => Ok(Json(review)),
        Err(RegenerateError::InvalidWeekStart) => Err(ApiError::validation(vec![FieldError::new(
            "week_start",
            "week_start must be a Monday.",
        )])),
        Err(RegenerateError::NoSourceEntries) => Err(ApiError::no_source_entries(
            "Cannot regenerate this Weekly Review because no Entries remain in that week.",
        )),
        Err(RegenerateError::Processing(err)) => Err(ApiError::from(err)),
        Err(RegenerateError::Io(err)) => {
            error!("Could not save regenerated Weekly Review {week_start}: {err}");
            Err(ApiError::internal(
                "The regenerated Weekly Review could not be saved.",
            ))
        }
    }
}

#[derive(Serialize)]
struct DeleteWeeklyReviewResponse {
    week_start: String,
    status: &'static str,
}

async fn remove_weekly_review(
    State(state): State<Arc<AppState>>,
    week_start: Result<Path<NaiveDate>, PathRejection>,
) -> Result<Json<DeleteWeeklyReviewResponse>, ApiError> {
    let Path(week_start) = week_start.map_err(map_week_start_path_rejection)?;
    validate_monday_week_start(week_start)?;
    let key = resolve_vault_key(&state)?;

    let trashed = delete_weekly_review(&state.settings.journals_dir, week_start, key.as_ref())
        .map_err(|err| {
            error!("Could not delete Weekly Review {week_start}: {err}");
            ApiError::internal("The Weekly Review could not be deleted.")
        })?;

    if trashed.is_none() {
        return Err(ApiError::not_found("Weekly Review not found."));
    }

    Ok(Json(DeleteWeeklyReviewResponse {
        week_start: week_start.format("%Y-%m-%d").to_string(),
        status: "deleted",
    }))
}

async fn create_entry(
    State(state): State<Arc<AppState>>,
    payload: Result<Json<EntryCreate>, JsonRejection>,
) -> Result<(StatusCode, Json<Entry>), ApiError> {
    let Json(body) = payload.map_err(map_json_rejection)?;
    let key = resolve_vault_key(&state)?;
    let entry = body
        .into_entry((state.clock)())
        .map_err(ApiError::validation)?;

    save_entry_with_key(&entry, &state.settings.journals_dir, key.as_ref()).map_err(|err| {
        error!("Could not save Entry {}: {}", entry.id, err);
        ApiError::internal("The Entry could not be saved to the journal.")
    })?;

    state
        .index
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .upsert(&entry);
    mark_entry_week_outdated(&state, &entry, key.as_ref());

    Ok((StatusCode::CREATED, Json(entry)))
}

async fn get_entry(
    State(state): State<Arc<AppState>>,
    entry_id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<EntryDetail>, ApiError> {
    let Path(entry_id) = entry_id.map_err(map_uuid_path_rejection)?;
    let key = resolve_vault_key(&state)?;
    let entry = load_entry_with_key(entry_id, &state.settings.journals_dir, key.as_ref())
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
    let key = resolve_vault_key(&state)?;

    let updated = update_entry_with_key(entry_id, validated, &state.settings.journals_dir, key.as_ref())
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
    mark_entry_week_outdated(&state, &updated, key.as_ref());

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
    let key = resolve_vault_key(&state)?;
    let existing = load_entry_with_key(entry_id, &state.settings.journals_dir, key.as_ref());
    let trashed = delete_entry_with_key(entry_id, &state.settings.journals_dir, key.as_ref())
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
    if let Some(entry) = existing {
        mark_entry_week_outdated(&state, &entry, key.as_ref());
    }

    Ok(Json(DeleteEntryResponse {
        id: entry_id.to_string(),
        status: "deleted",
    }))
}

async fn require_localhost_middleware(req: Request, next: Next) -> Response {
    let has_non_loopback_origin = req
        .headers()
        .get(header::ORIGIN)
        .is_some_and(|val| !val.to_str().is_ok_and(is_loopback_origin));

    if !is_loopback_request(&req) || has_non_loopback_origin {
        return ApiError::localhost_only(
            "This admin action is only available from localhost on your laptop.",
        )
        .into_response();
    }
    next.run(req).await
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
enum AuthVia {
    Bearer,
    Cookie,
    Localhost,
    None,
}

struct AuthResolution {
    authenticated: bool,
    via: AuthVia,
    is_localhost: bool,
    revoked: bool,
    device: Option<PairedDeviceSummary>,
    rejection_message: &'static str,
}

fn resolve_request_auth(state: &AppState, req: &Request) -> AuthResolution {
    let now = (state.clock)();
    let is_localhost = is_loopback_request(req);

    match extract_bearer_header(req.headers()) {
        BearerHeader::Token(token) => {
            if let Some(device) = state.auth.authenticate(&token, now) {
                return AuthResolution {
                    authenticated: true,
                    via: AuthVia::Bearer,
                    is_localhost,
                    revoked: false,
                    device: Some(device),
                    rejection_message: "",
                };
            }
            return AuthResolution {
                authenticated: false,
                via: AuthVia::None,
                is_localhost,
                revoked: true,
                device: None,
                rejection_message: "This device token is invalid or has been revoked. Pair this device again from your laptop.",
            };
        }
        BearerHeader::Malformed => {
            return AuthResolution {
                authenticated: false,
                via: AuthVia::None,
                is_localhost,
                revoked: true,
                device: None,
                rejection_message: "Authorization header must use Bearer <token> format.",
            };
        }
        BearerHeader::Missing => {}
    }

    if let Some(cookie_token) = extract_session_cookie(req.headers()) {
        if let Some(device) = state.auth.authenticate(&cookie_token, now) {
            return AuthResolution {
                authenticated: true,
                via: AuthVia::Cookie,
                is_localhost,
                revoked: false,
                device: Some(device),
                rejection_message: "",
            };
        }
        if !is_localhost {
            return AuthResolution {
                authenticated: false,
                via: AuthVia::None,
                is_localhost: false,
                revoked: true,
                device: None,
                rejection_message: "This device session is invalid or has been revoked. Scan a new QR pairing code from your laptop.",
            };
        }
    }

    if is_localhost {
        AuthResolution {
            authenticated: true,
            via: AuthVia::Localhost,
            is_localhost: true,
            revoked: false,
            device: None,
            rejection_message: "",
        }
    } else {
        AuthResolution {
            authenticated: false,
            via: AuthVia::None,
            is_localhost: false,
            revoked: false,
            device: None,
            rejection_message: "This device is not paired. Scan a one-time QR pairing code from your laptop's localhost admin page.",
        }
    }
}

async fn require_auth_middleware(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Response {
    let resolution = resolve_request_auth(&state, &req);
    if resolution.authenticated {
        next.run(req).await
    } else {
        ApiError::unauthorized(resolution.rejection_message).into_response()
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PairDeviceRequest {
    token: String,
    #[serde(default)]
    label: Option<String>,
}

#[derive(Debug, Serialize)]
struct PairDeviceResponse {
    token: String,
    device: PairedDeviceSummary,
}

async fn pair_device(
    State(state): State<Arc<AppState>>,
    payload: Result<Json<PairDeviceRequest>, JsonRejection>,
) -> Result<Response, ApiError> {
    let Json(body) = payload.map_err(map_json_rejection)?;
    if body.token.trim().is_empty() {
        return Err(ApiError::validation(vec![FieldError::new(
            "token",
            "Pairing token is required.",
        )]));
    }

    let now = (state.clock)();
    let (raw_device_token, device) = state
        .auth
        .exchange_pairing_token(&body.token, body.label.as_deref(), now)
        .map_err(|err| match err {
            PairingError::InvalidOrExpired => ApiError::invalid_pairing_token(
                "Pairing code is invalid, already used, or expired. Generate a new QR code on your laptop.",
            ),
            PairingError::Storage(msg) => {
                error!("Could not persist paired device: {msg}");
                ApiError::internal("Could not save paired device session.")
            }
        })?;

    let cookie_val = build_session_cookie_header(&raw_device_token);
    let body_json = serde_json::to_vec(&PairDeviceResponse {
        token: raw_device_token,
        device,
    })
    .map_err(|_| ApiError::internal("Could not serialize pairing response."))?;

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::SET_COOKIE, cookie_val)
        .body(Body::from(body_json))
        .map_err(|_| ApiError::internal("Could not build pairing response."))
}

#[derive(Debug, Serialize)]
struct AuthSessionResponse {
    authenticated: bool,
    via: AuthVia,
    is_localhost: bool,
    revoked: bool,
    device: Option<PairedDeviceSummary>,
}

async fn get_auth_session(
    State(state): State<Arc<AppState>>,
    req: Request,
) -> Json<AuthSessionResponse> {
    let resolution = resolve_request_auth(&state, &req);
    Json(AuthSessionResponse {
        authenticated: resolution.authenticated,
        via: resolution.via,
        is_localhost: resolution.is_localhost,
        revoked: resolution.revoked,
        device: resolution.device,
    })
}

#[derive(Serialize)]
struct AdminStatusResponse {
    mdns_hostname: String,
    port: u16,
    tls_enabled: bool,
    pairing_token_ttl_secs: u64,
    health: HealthResponse,
    vault: VaultStatus,
    indexed_entries: usize,
}

async fn admin_status(State(state): State<Arc<AppState>>) -> Json<AdminStatusResponse> {
    let Json(health_resp) = health(State(Arc::clone(&state))).await;
    let (vault, auto_locked) = state.vault.status((state.clock)());
    if auto_locked {
        clear_index(&state);
    }
    let indexed_entries = state
        .index
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .len();
    Json(AdminStatusResponse {
        mdns_hostname: state.settings.mdns_hostname.clone(),
        port: state.settings.port,
        tls_enabled: state.settings.tls_enabled,
        pairing_token_ttl_secs: state.settings.pairing_token_ttl_secs,
        health: health_resp,
        vault,
        indexed_entries,
    })
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreatePairingTokenRequest {
    #[serde(default)]
    label: Option<String>,
}

#[derive(Debug, Serialize)]
struct CreatePairingTokenResponse {
    token: String,
    pairing_url: String,
    qr_svg: String,
    expires_at: DateTime<Utc>,
    ttl_seconds: u64,
}

fn resolve_pairing_port(headers: &axum::http::HeaderMap, default_port: u16) -> u16 {
    let Some(host_val) = headers.get(header::HOST).and_then(|v| v.to_str().ok()) else {
        return default_port;
    };
    let trimmed = host_val.trim();
    let port_part = if let Some(rest) = trimmed.strip_prefix('[') {
        rest.split_once("]:").map(|(_, p)| p)
    } else {
        trimmed.rsplit_once(':').map(|(_, p)| p)
    };
    port_part
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(default_port)
}

async fn admin_create_pairing_token(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
    body_bytes: axum::body::Bytes,
) -> Result<Json<CreatePairingTokenResponse>, ApiError> {
    let parsed: CreatePairingTokenRequest = if body_bytes.is_empty() {
        CreatePairingTokenRequest::default()
    } else {
        serde_json::from_slice(&body_bytes).map_err(|_| {
            ApiError::validation(vec![FieldError::new(
                "request",
                "Request body must be valid JSON.",
            )])
        })?
    };

    let now = (state.clock)();
    let issued = state.auth.create_pairing_token(
        now,
        parsed.label.as_deref(),
        state.settings.pairing_token_ttl_secs,
    );

    let scheme = if state.settings.tls_enabled {
        "https"
    } else {
        "http"
    };
    let port = resolve_pairing_port(&headers, state.settings.port);
    let is_default_port =
        (scheme == "https" && port == 443) || (scheme == "http" && port == 80);
    let pairing_url = if is_default_port {
        format!(
            "{scheme}://{}/?pair={}",
            state.settings.mdns_hostname, issued.raw_token
        )
    } else {
        format!(
            "{scheme}://{}:{port}/?pair={}",
            state.settings.mdns_hostname, issued.raw_token
        )
    };

    let qr_svg = crate::qr::render_svg(&pairing_url).map_err(|err| {
        error!("Could not render QR code SVG: {err}");
        ApiError::internal("Could not generate QR pairing code.")
    })?;

    Ok(Json(CreatePairingTokenResponse {
        token: issued.raw_token,
        pairing_url,
        qr_svg,
        expires_at: issued.expires_at,
        ttl_seconds: issued.ttl_seconds,
    }))
}

#[derive(Debug, Serialize)]
struct AdminDevicesResponse {
    devices: Vec<PairedDeviceSummary>,
}

async fn admin_list_devices(State(state): State<Arc<AppState>>) -> Json<AdminDevicesResponse> {
    Json(AdminDevicesResponse {
        devices: state.auth.list_active_devices(),
    })
}

#[derive(Debug, Serialize)]
struct RevokeDeviceResponse {
    id: String,
    revoked: bool,
}

async fn admin_revoke_device(
    State(state): State<Arc<AppState>>,
    device_id: Result<Path<Uuid>, PathRejection>,
) -> Result<Json<RevokeDeviceResponse>, ApiError> {
    let Path(device_id) = device_id.map_err(|_| {
        ApiError::validation(vec![FieldError::new(
            "device_id",
            "Must be a valid UUID.",
        )])
    })?;

    let now = (state.clock)();
    let revoked = state.auth.revoke_device(device_id, now).map_err(|err| {
        error!("Could not revoke device {device_id}: {err}");
        ApiError::internal("Could not revoke paired device.")
    })?;

    if !revoked {
        return Err(ApiError::not_found("Paired device not found."));
    }

    Ok(Json(RevokeDeviceResponse {
        id: device_id.to_string(),
        revoked: true,
    }))
}

// ---------------------------------------------------------------------------
// Vault (RAM-only unlock/lock) & Localhost Encryption Administration
// ---------------------------------------------------------------------------

async fn get_vault_status(State(state): State<Arc<AppState>>) -> Json<VaultStatus> {
    let (status, auto_locked) = state.vault.status((state.clock)());
    if auto_locked {
        clear_index(&state);
    }
    Json(status)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UnlockVaultRequest {
    passphrase: String,
}

async fn unlock_vault(
    State(state): State<Arc<AppState>>,
    payload: Result<Json<UnlockVaultRequest>, JsonRejection>,
) -> Result<Json<VaultStatus>, ApiError> {
    let Json(body) = payload.map_err(map_json_rejection)?;
    if body.passphrase.is_empty() {
        return Err(ApiError::validation(vec![FieldError::new(
            "passphrase",
            "Passphrase is required.",
        )]));
    }

    let now = (state.clock)();
    let key = state.vault.unlock(&body.passphrase, now).map_err(|err| match err {
        VaultError::InvalidPassphrase => {
            ApiError::invalid_passphrase("Incorrect passphrase. Try again.")
        }
        VaultError::NotEnabled => ApiError::conflict(
            "ENCRYPTION_NOT_ENABLED",
            "Passphrase encryption is not enabled for this journal.",
        ),
        other => {
            error!("Could not unlock journal vault: {other}");
            ApiError::internal("Could not unlock journal.")
        }
    })?;

    let count = state
        .index
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .rebuild_with_key(&state.settings.journals_dir, Some(&key));
    info!("Journal unlocked; indexed {count} encrypted entries in RAM.");

    let (status, _) = state.vault.status(now);
    Ok(Json(status))
}

async fn lock_vault(State(state): State<Arc<AppState>>) -> Json<VaultStatus> {
    if state.vault.lock() {
        clear_index(&state);
        info!("Journal locked; cleared encryption key and in-memory search index.");
    }
    let (status, _) = state.vault.status((state.clock)());
    Json(status)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EnableEncryptionRequest {
    passphrase: String,
    #[serde(default)]
    idle_lock_secs: Option<u64>,
}

#[derive(Debug, Serialize)]
struct EnableEncryptionResponse {
    status: VaultStatus,
    migrated_entries: usize,
}

async fn admin_enable_encryption(
    State(state): State<Arc<AppState>>,
    payload: Result<Json<EnableEncryptionRequest>, JsonRejection>,
) -> Result<Json<EnableEncryptionResponse>, ApiError> {
    let Json(body) = payload.map_err(map_json_rejection)?;
    let now = (state.clock)();

    crate::backup::cleanup_complete(&state.settings.journals_dir).map_err(|_| {
        ApiError::internal("Restart the server to recover the previous import before enabling encryption.")
    })?;
    let (key, migrated_entries) = state
        .vault
        .enable_and_migrate(&body.passphrase, body.idle_lock_secs, now)
        .map_err(|err| match err {
            VaultError::WeakPassphrase(msg) => {
                ApiError::validation(vec![FieldError::new("passphrase", msg)])
            }
            VaultError::InvalidSetting(msg) => {
                ApiError::validation(vec![FieldError::new("idle_lock_secs", msg)])
            }
            VaultError::AlreadyEnabled => ApiError::conflict(
                "ENCRYPTION_ALREADY_ENABLED",
                "Passphrase encryption is already enabled for this journal.",
            ),
            other => {
                error!("Could not enable journal encryption: {other}");
                ApiError::internal("Could not enable encryption and migrate entries.")
            }
        })?;

    let indexed = state
        .index
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .rebuild_with_key(&state.settings.journals_dir, Some(&key));
    info!(
        "Enabled passphrase encryption; migrated {migrated_entries} entries and indexed {indexed} in RAM."
    );

    let (status, _) = state.vault.status(now);
    Ok(Json(EnableEncryptionResponse {
        status,
        migrated_entries,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateEncryptionSettingsRequest {
    idle_lock_secs: u64,
}

async fn admin_update_encryption_settings(
    State(state): State<Arc<AppState>>,
    payload: Result<Json<UpdateEncryptionSettingsRequest>, JsonRejection>,
) -> Result<Json<VaultStatus>, ApiError> {
    let Json(body) = payload.map_err(map_json_rejection)?;
    let now = (state.clock)();
    let status = state
        .vault
        .set_idle_lock_secs(body.idle_lock_secs, now)
        .map_err(|err| match err {
            VaultError::InvalidSetting(msg) => {
                ApiError::validation(vec![FieldError::new("idle_lock_secs", msg)])
            }
            VaultError::NotEnabled => ApiError::conflict(
                "ENCRYPTION_NOT_ENABLED",
                "Enable passphrase encryption before configuring idle auto-lock.",
            ),
            other => {
                error!("Could not update encryption settings: {other}");
                ApiError::internal("Could not save encryption settings.")
            }
        })?;
    Ok(Json(status))
}

// ---------------------------------------------------------------------------
// Plaintext Export (localhost-only, requires unlocked vault when encrypted)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct ExportQuery {
    format: Option<String>,
}

async fn export_journal(
    State(state): State<Arc<AppState>>,
    query: Result<Query<ExportQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    let Query(params) = query.map_err(|_| {
        ApiError::validation(vec![FieldError::new(
            "format",
            "Invalid query parameters.",
        )])
    })?;
    let format_raw = params.format.as_deref().unwrap_or("json");
    let format = ExportFormat::parse(format_raw).ok_or_else(|| {
        ApiError::validation(vec![FieldError::new(
            "format",
            "Must be one of json, markdown, zip.",
        )])
    })?;

    let key = resolve_vault_key(&state)?;
    let entries = load_all_entries_with_key(&state.settings.journals_dir, key.as_ref());
    let now = (state.clock)();
    // Saved Weekly Reviews are exported even while generation is disabled: they are
    // the Author's stored data and belong in a complete backup.
    let weekly_reviews = list_weekly_reviews(
        &state.settings.journals_dir,
        &entries,
        state.settings.day_boundary_hour,
        now,
        key.as_ref(),
    );
    let day_boundary_hour = state.settings.day_boundary_hour;

    let (content_type, filename, bytes) = match format {
        ExportFormat::Json => (
            "application/json; charset=utf-8",
            "nightly-journal-export.json",
            render_json_export(&entries, &weekly_reviews, day_boundary_hour, now),
        ),
        ExportFormat::Markdown => (
            "text/markdown; charset=utf-8",
            "nightly-journal-export.md",
            render_markdown_export(&entries, &weekly_reviews, day_boundary_hour),
        ),
        ExportFormat::Zip => (
            "application/zip",
            "nightly-journal-export.zip",
            render_markdown_zip_export(&entries, &weekly_reviews, day_boundary_hour).map_err(|err| {
                error!("Could not build ZIP export: {err}");
                ApiError::internal("Could not generate ZIP export.")
            })?,
        ),
    };

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{filename}\""),
        )
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(bytes))
        .map_err(|_| ApiError::internal("Could not build export response."))
}

async fn export_single_entry(
    State(state): State<Arc<AppState>>,
    entry_id: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<ExportQuery>, QueryRejection>,
) -> Result<Response, ApiError> {
    let Path(entry_id) = entry_id.map_err(map_uuid_path_rejection)?;
    let Query(params) = query.map_err(|_| {
        ApiError::validation(vec![FieldError::new(
            "format",
            "Invalid query parameters.",
        )])
    })?;
    let format_raw = params.format.as_deref().unwrap_or("markdown");
    let format = SingleEntryExportFormat::parse(format_raw).ok_or_else(|| {
        ApiError::validation(vec![FieldError::new(
            "format",
            "Must be one of markdown, text, pdf, json.",
        )])
    })?;

    let key = resolve_vault_key(&state)?;
    let entry = load_entry_with_key(entry_id, &state.settings.journals_dir, key.as_ref())
        .ok_or_else(|| ApiError::not_found("Entry not found."))?;
    let boundary = state.settings.day_boundary_hour;

    let (content_type, ext, bytes) = match format {
        SingleEntryExportFormat::Markdown => (
            "text/markdown; charset=utf-8",
            "md",
            render_entry_markdown(&entry, boundary).into_bytes(),
        ),
        SingleEntryExportFormat::Text => (
            "text/plain; charset=utf-8",
            "txt",
            render_entry_text(&entry, boundary).into_bytes(),
        ),
        SingleEntryExportFormat::Pdf => (
            "application/pdf",
            "pdf",
            render_entry_pdf(&entry, boundary)
                .map_err(|message| ApiError::validation(vec![FieldError::new("format", message)]))?,
        ),
        SingleEntryExportFormat::Json => (
            "application/json; charset=utf-8",
            "json",
            render_entry_json(&entry, boundary),
        ),
    };

    let filename = entry_export_filename(&entry, boundary, ext);
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"{filename}\""),
        )
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(bytes))
        .map_err(|_| ApiError::internal("Could not build Entry export response."))
}
