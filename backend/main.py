"""FastAPI entrypoint for the Voice Journal backend.

* ``GET /health`` — always returns 200 while the API is responsive, reporting
  transcription and processing readiness separately (see ADR 0003) so an
  llama-server outage never blocks recording or transcription.
* ``POST /transcribe`` — accepts a Recording, returns its Transcript and the
  backend-measured duration, then discards the audio unless ``RETAIN_AUDIO=true``.
* ``POST /process`` — accepts a Transcript, returns a Draft. A pure function:
  it never writes to disk, and failures use a stable error envelope so the
  frontend can offer a retry without losing the Transcript.

The Whisper model is loaded once at startup so device and model problems surface
before the Author records.
"""

from __future__ import annotations

import logging
import os
import re
import tempfile
from collections.abc import Callable
from contextlib import asynccontextmanager
from datetime import date, datetime, timezone
from pathlib import Path
from typing import Annotated
from uuid import UUID

import httpx
from fastapi import FastAPI, File, HTTPException, Query, Request, UploadFile
from fastapi.responses import JSONResponse, Response
from fastapi.staticfiles import StaticFiles
from pydantic import BaseModel, ConfigDict, Field, field_validator

from backend.config import Settings, get_settings
from backend.errors import (
    BodySizeLimitMiddleware,
    error_response,
    register_error_handlers,
)
from backend.export import (
    ExportFormat,
    SingleEntryExportFormat,
    entry_export_filename,
    render_entry_markdown,
    render_entry_pdf,
    render_entry_text,
    render_json_export,
    render_markdown_export,
    render_markdown_zip_export,
)
from backend.index import EntryIndex
from backend.journal import (
    delete_entry,
    initialize_journal_directories,
    journal_day_for,
    load_all_entries,
    load_entry,
    save_entry,
    update_entry,
)
from backend.lan import (
    LAN_SESSION_COOKIE_NAME,
    MAX_LAN_PASSWORD_LENGTH,
    MIN_LAN_PASSWORD_LENGTH,
    LanAuthManager,
    LanPhoneAccessMiddleware,
    certificate_trust_instructions,
    is_loopback_host,
    lan_state_directory,
    resolve_server_config,
)
from backend.llm import (
    LLMUnavailableError,
    ProcessingFailedError,
    ProcessingTimeoutError,
    check_llama_server,
    process_transcript,
)
from backend.models import (
    MAX_EXISTING_TAGS,
    MAX_PROMPT_CHARS,
    MAX_QUERY_CHARS,
    MAX_TAG_CHARS,
    MAX_TRANSCRIPT_CHARS,
    Draft,
    Entry,
    EntryCreate,
    EntryDetail,
    EntryMetadata,
    EntryUpdate,
    Insights,
    WeeklyReview,
    normalize_tags,
    validate_optional_prompt,
)
from backend.prompts import DEFAULT_PROMPTS
from backend.stt import (
    AudioTooLongError,
    AudioTooShortError,
    EmptyTranscriptError,
    Transcriber,
    UnreadableAudioError,
)
from backend.weekly_reviews import (
    NoSourceEntriesError,
    mark_week_outdated,
    sync_completed_weeks,
    week_start_for,
)
from backend.weekly_reviews import (
    delete_review as delete_weekly_review,
)
from backend.weekly_reviews import (
    is_enabled as is_weekly_reviews_enabled,
)
from backend.weekly_reviews import (
    list_reviews as list_weekly_reviews,
)
from backend.weekly_reviews import (
    load_review as load_weekly_review,
)
from backend.weekly_reviews import (
    regenerate_review as regenerate_weekly_review,
)
from backend.weekly_reviews import (
    set_enabled as set_weekly_reviews_enabled,
)

logging.basicConfig(level=logging.INFO)
logger = logging.getLogger(__name__)


class ProcessRequest(BaseModel):
    """Body of ``POST /process``.

    ``existing_tags`` is the Author's current tag vocabulary, passed into the
    prompt as preferred terms so the model reuses them instead of inventing
    near-duplicates.
    """

    model_config = ConfigDict(extra="forbid")

    transcript: str = Field(min_length=1, max_length=MAX_TRANSCRIPT_CHARS)
    existing_tags: list[str] = Field(default_factory=list, max_length=MAX_EXISTING_TAGS)
    prompt: str | None = Field(default=None, max_length=MAX_PROMPT_CHARS)

    @field_validator("transcript")
    @classmethod
    def _transcript_must_not_be_blank(cls, value: str) -> str:
        if not value.strip():
            raise ValueError("must not be blank")
        return value

    @field_validator("existing_tags")
    @classmethod
    def _validate_existing_tags(cls, tags: list[str]) -> list[str]:
        return normalize_tags(tags)

    @field_validator("prompt")
    @classmethod
    def _validate_prompt(cls, value: str | None) -> str | None:
        return validate_optional_prompt(value)


class LanLoginRequest(BaseModel):
    """Body of ``POST /lan/login``."""

    model_config = ConfigDict(extra="forbid")

    password: str = Field(min_length=1, max_length=MAX_LAN_PASSWORD_LENGTH)


class LanPasswordUpdateRequest(BaseModel):
    """Body of ``POST /lan/password`` (desktop-only)."""

    model_config = ConfigDict(extra="forbid")

    password: str = Field(
        min_length=MIN_LAN_PASSWORD_LENGTH,
        max_length=MAX_LAN_PASSWORD_LENGTH,
    )

    @field_validator("password")
    @classmethod
    def _password_must_not_be_blank(cls, value: str) -> str:
        if not value.strip():
            raise ValueError("must not be blank")
        return value


class WeeklyReviewSettingsRequest(BaseModel):
    """Body of ``PUT /weekly-reviews/settings``."""

    model_config = ConfigDict(extra="forbid")

    enabled: bool


class WeeklyReviewRegenerateRequest(BaseModel):
    """Body of ``POST /weekly-reviews/{week_start}/regenerate``."""

    model_config = ConfigDict(extra="forbid")

    confirmed: bool


class WeeklyReviewListResponse(BaseModel):
    """Response of ``GET /weekly-reviews``."""

    enabled: bool
    reviews: list[WeeklyReview]


class WeeklyReviewSyncResponse(BaseModel):
    """Response of ``POST /weekly-reviews/sync``."""

    enabled: bool
    generated_weeks: list[date]
    reviews: list[WeeklyReview]
    error: str | None = None


_SAFE_RECORDING_SUFFIX = re.compile(r"\.[a-z0-9]{1,10}")
_UPLOAD_CHUNK_BYTES = 64 * 1024


# Author-safe messages per error code; raw provider errors stay in the server log.
_PROCESS_ERRORS: dict[type, tuple[int, str, str]] = {
    LLMUnavailableError: (
        503,
        "LLM_UNAVAILABLE",
        "The LLM server is unavailable. Start llama-server and try again.",
    ),
    ProcessingFailedError: (
        502,
        "PROCESSING_FAILED",
        "The model could not produce a valid draft. Try again.",
    ),
    ProcessingTimeoutError: (
        504,
        "PROCESSING_TIMEOUT",
        "Processing took longer than 120 seconds. Try again.",
    ),
}


def _load_transcriber(settings: Settings) -> Transcriber | None:
    """Load the Whisper model, returning ``None`` (loudly) if it fails.

    Loading at startup means a bad model size or missing device surfaces here,
    not on the Author's first recording. A failure leaves the API responsive in a
    degraded state rather than crashing the process.
    """

    try:
        return Transcriber.load(settings)
    except Exception:
        logger.exception(
            "Failed to load the Whisper model '%s'; transcription is unavailable. "
            "Check WHISPER_MODEL and WHISPER_DEVICE.",
            settings.whisper_model,
        )
        return None


@asynccontextmanager
async def _lifespan(app: FastAPI):
    settings = app.state.settings
    journals_dir = Path(settings.journals_dir)
    initialize_journal_directories(journals_dir)
    count = app.state.entry_index.rebuild(journals_dir)
    logger.info("Indexed %d journal entries from %s.", count, journals_dir)
    loader = app.state.transcriber_loader or _load_transcriber
    app.state.transcriber = loader(settings)
    llama_ready = check_llama_server(
        settings.llama_server_url,
        transport=app.state.llm_transport,
    )
    if llama_ready:
        logger.info("llama-server is reachable at %s.", settings.llama_server_url)
    else:
        logger.warning(
            "llama-server is unreachable at %s; processing will be degraded until "
            "it is available. Recording and transcription are unaffected.",
            settings.llama_server_url,
        )
    if llama_ready and is_weekly_reviews_enabled(
        journals_dir,
        default_enabled=settings.weekly_reviews_enabled,
    ):
        sync_result = sync_completed_weeks(
            journals_dir,
            entries=load_all_entries(journals_dir),
            settings=settings,
            now=_current_time(),
            transport=app.state.llm_transport,
        )
        if sync_result.generated_weeks:
            logger.info(
                "Generated %d Weekly Review(s) on startup: %s",
                len(sync_result.generated_weeks),
                ", ".join(day.isoformat() for day in sync_result.generated_weeks),
            )
    yield


def create_app(
    settings: Settings | None = None,
    *,
    transcriber_loader: Callable[[Settings], Transcriber | None] | None = None,
    llm_transport: httpx.BaseTransport | None = None,
) -> FastAPI:
    settings = settings or get_settings()
    app = FastAPI(title="Voice Journal", lifespan=_lifespan)
    register_error_handlers(app)
    lan_auth = LanAuthManager(
        lan_state_directory(settings),
        initial_password=settings.lan_capture_password,
        session_ttl_seconds=settings.lan_session_ttl_seconds,
    )
    lan_bind = resolve_server_config(settings)
    app.add_middleware(
        BodySizeLimitMiddleware,
        max_json_body_bytes=settings.max_json_body_bytes,
        max_recording_upload_bytes=settings.max_recording_upload_bytes,
    )
    app.add_middleware(
        LanPhoneAccessMiddleware,
        lan_enabled=settings.lan_capture_enabled,
        auth_manager=lan_auth,
    )
    app.state.settings = settings
    app.state.lan_auth = lan_auth
    app.state.lan_bind = lan_bind
    app.state.transcriber = None
    app.state.transcriber_loader = transcriber_loader
    app.state.llm_transport = llm_transport
    app.state.entry_index = EntryIndex()

    def _is_desktop_request(request: Request) -> bool:
        client_host = request.client.host if request.client else None
        return is_loopback_host(client_host)

    def _require_desktop(request: Request) -> None:
        if not _is_desktop_request(request):
            raise HTTPException(
                status_code=403,
                detail="This endpoint is only available on the desktop.",
            )

    @app.get("/lan/session")
    def get_lan_session(request: Request) -> dict:
        is_desktop = _is_desktop_request(request)
        bind = app.state.lan_bind
        if is_desktop:
            return {
                "client_mode": "desktop",
                "lan_enabled": app.state.settings.lan_capture_enabled,
                "authenticated": True,
                "password_configured": app.state.lan_auth.is_password_configured(),
                "cert_fingerprint_sha256": bind.cert_fingerprint_sha256,
            }
        token = request.cookies.get(LAN_SESSION_COOKIE_NAME)
        authenticated = app.state.lan_auth.validate_session(token)
        return {
            "client_mode": "phone",
            "lan_enabled": app.state.settings.lan_capture_enabled,
            "authenticated": authenticated,
            "password_configured": app.state.lan_auth.is_password_configured(),
            "cert_fingerprint_sha256": bind.cert_fingerprint_sha256,
            "trust_instructions": certificate_trust_instructions(
                lan_urls=bind.lan_urls,
                fingerprint_sha256=bind.cert_fingerprint_sha256,
                port=bind.port,
            ),
        }

    @app.get("/lan/status")
    def get_lan_status(request: Request) -> dict:
        _require_desktop(request)
        bind = app.state.lan_bind
        return {
            "enabled": app.state.settings.lan_capture_enabled,
            "host": bind.host,
            "port": bind.port,
            "use_https": bind.use_https,
            "lan_urls": list(bind.lan_urls),
            "cert_fingerprint_sha256": bind.cert_fingerprint_sha256,
            "cert_download_url": "/lan/certificate" if bind.use_https else None,
            "password_configured": app.state.lan_auth.is_password_configured(),
            "active_phone_sessions": app.state.lan_auth.active_session_count(),
            "trust_instructions": (
                certificate_trust_instructions(
                    lan_urls=bind.lan_urls,
                    fingerprint_sha256=bind.cert_fingerprint_sha256,
                    port=bind.port,
                )
                if bind.use_https
                else None
            ),
        }

    @app.get("/lan/certificate")
    def download_lan_certificate() -> Response:
        bind = app.state.lan_bind
        if not app.state.settings.lan_capture_enabled or not bind.ssl_certfile:
            raise HTTPException(
                status_code=404,
                detail="LAN phone capture is disabled; no local certificate is active.",
            )
        cert_bytes = Path(bind.ssl_certfile).read_bytes()
        return _attachment_response(
            cert_bytes,
            "application/x-x509-ca-cert",
            "nightly-journal-lan.crt",
        )

    @app.post("/lan/login")
    def lan_login(request: Request, body: LanLoginRequest) -> JSONResponse:
        if not app.state.settings.lan_capture_enabled:
            return error_response(
                403,
                code="LAN_DISABLED",
                message="LAN phone capture is disabled on this desktop.",
                retryable=False,
            )
        if not app.state.lan_auth.is_password_configured():
            return error_response(
                503,
                code="LAN_PASSWORD_NOT_SET",
                message="Set a shared LAN password on the desktop before signing in from a phone.",
                retryable=False,
            )
        token = app.state.lan_auth.create_session(body.password)
        if token is None:
            return error_response(
                401,
                code="INVALID_CREDENTIALS",
                message="The LAN password is incorrect.",
                retryable=False,
            )
        response = JSONResponse(status_code=200, content={"authenticated": True})
        response.set_cookie(
            key=LAN_SESSION_COOKIE_NAME,
            value=token,
            httponly=True,
            secure=request.url.scheme == "https",
            samesite="strict",
            max_age=app.state.settings.lan_session_ttl_seconds,
            path="/",
        )
        return response

    @app.post("/lan/logout")
    def lan_logout(request: Request) -> JSONResponse:
        token = request.cookies.get(LAN_SESSION_COOKIE_NAME)
        app.state.lan_auth.revoke_session(token)
        response = JSONResponse(status_code=200, content={"authenticated": False})
        response.delete_cookie(
            key=LAN_SESSION_COOKIE_NAME,
            path="/",
            httponly=True,
            secure=request.url.scheme == "https",
            samesite="strict",
        )
        return response

    @app.post("/lan/password")
    def update_lan_password(
        request: Request,
        body: LanPasswordUpdateRequest,
    ) -> dict:
        _require_desktop(request)
        try:
            revoked = app.state.lan_auth.set_password(body.password)
        except ValueError as error:
            raise HTTPException(status_code=422, detail=str(error)) from error
        return {
            "password_configured": True,
            "revoked_sessions": revoked,
        }

    @app.post("/lan/sessions/revoke")
    def revoke_lan_sessions(request: Request) -> dict:
        _require_desktop(request)
        revoked = app.state.lan_auth.revoke_all_sessions()
        return {"revoked_sessions": revoked}

    @app.get("/health")
    def health() -> dict:
        transcriber = app.state.transcriber
        transcription_ready = transcriber is not None
        processing_ready = check_llama_server(
            app.state.settings.llama_server_url,
            transport=app.state.llm_transport,
        )
        status = "ready" if transcription_ready and processing_ready else "degraded"
        return {
            "status": status,
            "transcription": {
                "ready": transcription_ready,
                "device": transcriber.device if transcriber else None,
            },
            "processing": {"ready": processing_ready},
        }

    @app.post("/transcribe")
    async def transcribe(audio: Annotated[UploadFile, File()]) -> dict:
        transcriber = app.state.transcriber
        if transcriber is None:
            raise HTTPException(
                status_code=503,
                detail="Transcription is unavailable. The model failed to load.",
            )

        content = await _read_upload_bounded(
            audio,
            max_bytes=app.state.settings.max_recording_upload_bytes,
        )
        if not content:
            raise HTTPException(status_code=422, detail="The uploaded audio was empty.")

        suffix = _safe_recording_suffix(audio.filename)
        descriptor, audio_path = tempfile.mkstemp(prefix="recording-", suffix=suffix)
        try:
            with os.fdopen(descriptor, "wb") as handle:
                handle.write(content)
            result = transcriber.transcribe(audio_path)
        except (
            AudioTooShortError,
            EmptyTranscriptError,
            UnreadableAudioError,
        ) as error:
            raise HTTPException(status_code=422, detail=str(error))
        except AudioTooLongError as error:
            raise HTTPException(status_code=413, detail=str(error))
        finally:
            if app.state.settings.retain_audio:
                logger.info("RETAIN_AUDIO is set; keeping recording at %s", audio_path)
            else:
                _discard(audio_path)

        return {
            "transcript": result.transcript,
            "audio_duration_seconds": result.audio_duration_seconds,
        }

    @app.get("/prompts", response_model=list[str])
    def list_prompts() -> list[str]:
        return list(DEFAULT_PROMPTS)

    @app.post("/process", response_model=Draft)
    def process(request: ProcessRequest) -> Draft | JSONResponse:
        return _run_processing(
            request.transcript,
            app.state.settings,
            existing_tags=request.existing_tags,
            prompt=request.prompt,
            endpoint="/process",
            transport=app.state.llm_transport,
        )

    @app.get("/entries", response_model=list[EntryMetadata])
    def list_entries(
        q: Annotated[str | None, Query(max_length=MAX_QUERY_CHARS)] = None,
        tag: Annotated[str | None, Query(max_length=MAX_TAG_CHARS)] = None,
    ) -> list[EntryMetadata]:
        return app.state.entry_index.list_entries(
            day_boundary_hour=app.state.settings.day_boundary_hour,
            query=q,
            tag=tag,
        )

    @app.get("/tags", response_model=list[str])
    def list_tags() -> list[str]:
        return app.state.entry_index.list_tags()

    @app.get("/insights", response_model=Insights)
    def get_insights() -> Insights:
        return app.state.entry_index.insights(
            day_boundary_hour=app.state.settings.day_boundary_hour,
            now=_current_time(),
        )

    def _mark_entry_week_outdated(entry: Entry) -> None:
        day = journal_day_for(entry.created_at, app.state.settings.day_boundary_hour)
        mark_week_outdated(
            Path(app.state.settings.journals_dir),
            week_start_for(day),
            now=_current_time(),
        )

    @app.get("/weekly-reviews/settings")
    def get_weekly_reviews_settings() -> dict[str, bool]:
        journals_dir = Path(app.state.settings.journals_dir)
        enabled = is_weekly_reviews_enabled(
            journals_dir,
            default_enabled=app.state.settings.weekly_reviews_enabled,
        )
        return {"enabled": enabled}

    @app.put("/weekly-reviews/settings")
    def update_weekly_reviews_settings(
        body: WeeklyReviewSettingsRequest,
    ) -> dict[str, bool]:
        journals_dir = Path(app.state.settings.journals_dir)
        enabled = set_weekly_reviews_enabled(journals_dir, body.enabled)
        return {"enabled": enabled}

    @app.get("/weekly-reviews", response_model=WeeklyReviewListResponse)
    def get_weekly_reviews() -> WeeklyReviewListResponse:
        journals_dir = Path(app.state.settings.journals_dir)
        enabled = is_weekly_reviews_enabled(
            journals_dir,
            default_enabled=app.state.settings.weekly_reviews_enabled,
        )
        if not enabled:
            return WeeklyReviewListResponse(enabled=False, reviews=[])
        reviews = list_weekly_reviews(
            journals_dir,
            entries=load_all_entries(journals_dir),
            day_boundary_hour=app.state.settings.day_boundary_hour,
            now=_current_time(),
        )
        return WeeklyReviewListResponse(enabled=True, reviews=reviews)

    @app.post("/weekly-reviews/sync", response_model=WeeklyReviewSyncResponse)
    def sync_weekly_reviews() -> WeeklyReviewSyncResponse:
        journals_dir = Path(app.state.settings.journals_dir)
        result = sync_completed_weeks(
            journals_dir,
            entries=load_all_entries(journals_dir),
            settings=app.state.settings,
            now=_current_time(),
            transport=app.state.llm_transport,
        )
        return WeeklyReviewSyncResponse(
            enabled=result.enabled,
            generated_weeks=result.generated_weeks,
            reviews=result.reviews,
            error=result.error,
        )

    @app.post("/weekly-reviews/{week_start}/regenerate", response_model=WeeklyReview)
    def regenerate_weekly_review_endpoint(
        week_start: date,
        body: WeeklyReviewRegenerateRequest,
    ) -> WeeklyReview | JSONResponse:
        journals_dir = Path(app.state.settings.journals_dir)
        enabled = is_weekly_reviews_enabled(
            journals_dir,
            default_enabled=app.state.settings.weekly_reviews_enabled,
        )
        if not enabled:
            return error_response(
                403,
                code="WEEKLY_REVIEWS_DISABLED",
                message="Weekly Reviews are currently disabled.",
                retryable=False,
            )
        if week_start.weekday() != 0:
            raise HTTPException(
                status_code=422,
                detail="week_start must be a Monday.",
            )
        if not body.confirmed:
            return error_response(
                409,
                code="CONFIRMATION_REQUIRED",
                message="Explicit confirmation is required before regenerating a Weekly Review.",
                retryable=False,
            )
        if load_weekly_review(journals_dir, week_start) is None:
            raise HTTPException(status_code=404, detail="Weekly Review not found.")

        try:
            return regenerate_weekly_review(
                journals_dir,
                week_start,
                entries=load_all_entries(journals_dir),
                settings=app.state.settings,
                now=_current_time(),
                transport=app.state.llm_transport,
            )
        except NoSourceEntriesError as error:
            return error_response(
                409,
                code="NO_SOURCE_ENTRIES",
                message=str(error),
                retryable=False,
            )
        except tuple(_PROCESS_ERRORS) as error:
            status, code, message = _PROCESS_ERRORS[type(error)]
            logger.error(
                "/weekly-reviews/%s/regenerate failed with %s: %s",
                week_start.isoformat(),
                code,
                error,
            )
            return error_response(
                status,
                code=code,
                message=message,
                retryable=True,
            )

    @app.delete("/weekly-reviews/{week_start}")
    def remove_weekly_review(week_start: date) -> dict[str, str]:
        if week_start.weekday() != 0:
            raise HTTPException(
                status_code=422,
                detail="week_start must be a Monday.",
            )
        journals_dir = Path(app.state.settings.journals_dir)
        try:
            trashed_path = delete_weekly_review(journals_dir, week_start)
        except OSError as error:
            logger.exception("Could not delete Weekly Review %s.", week_start.isoformat())
            raise HTTPException(
                status_code=500,
                detail="The Weekly Review could not be deleted.",
            ) from error
        if trashed_path is None:
            raise HTTPException(status_code=404, detail="Weekly Review not found.")
        return {"week_start": week_start.isoformat(), "status": "deleted"}

    @app.get("/export")
    def export_entries(format: ExportFormat = ExportFormat.JSON) -> Response:
        entries = load_all_entries(Path(app.state.settings.journals_dir))
        day_boundary_hour = app.state.settings.day_boundary_hour
        if format is ExportFormat.MARKDOWN:
            return _attachment_response(
                render_markdown_export(entries, day_boundary_hour=day_boundary_hour),
                "text/markdown; charset=utf-8",
                "voice-journal-export.md",
            )
        if format is ExportFormat.ZIP:
            return _attachment_response(
                render_markdown_zip_export(entries, day_boundary_hour=day_boundary_hour),
                "application/zip",
                "voice-journal-export.zip",
            )
        return _attachment_response(
            render_json_export(
                entries,
                day_boundary_hour=day_boundary_hour,
                exported_at=_current_time(),
            ),
            "application/json; charset=utf-8",
            "voice-journal-export.json",
        )

    @app.get("/entries/{entry_id}/export")
    def export_single_entry(
        entry_id: UUID,
        format: SingleEntryExportFormat = SingleEntryExportFormat.MARKDOWN,
    ) -> Response:
        entry = load_entry(entry_id, Path(app.state.settings.journals_dir))
        if entry is None:
            raise HTTPException(status_code=404, detail="Entry not found.")
        day_boundary_hour = app.state.settings.day_boundary_hour
        if format is SingleEntryExportFormat.JSON:
            return _attachment_response(
                render_json_export(
                    [entry],
                    day_boundary_hour=day_boundary_hour,
                    exported_at=_current_time(),
                ),
                "application/json; charset=utf-8",
                entry_export_filename(entry, day_boundary_hour=day_boundary_hour, extension="json"),
            )
        if format is SingleEntryExportFormat.TEXT:
            return _attachment_response(
                render_entry_text(entry, day_boundary_hour=day_boundary_hour).encode("utf-8"),
                "text/plain; charset=utf-8",
                entry_export_filename(entry, day_boundary_hour=day_boundary_hour, extension="txt"),
            )
        if format is SingleEntryExportFormat.PDF:
            return _attachment_response(
                render_entry_pdf(entry, day_boundary_hour=day_boundary_hour),
                "application/pdf",
                entry_export_filename(entry, day_boundary_hour=day_boundary_hour, extension="pdf"),
            )
        return _attachment_response(
            render_entry_markdown(entry, day_boundary_hour=day_boundary_hour).encode("utf-8"),
            "text/markdown; charset=utf-8",
            entry_export_filename(entry, day_boundary_hour=day_boundary_hour, extension="md"),
        )

    @app.get("/entries/{entry_id}", response_model=EntryDetail)
    def get_entry(entry_id: UUID) -> EntryDetail:
        entry = load_entry(entry_id, Path(app.state.settings.journals_dir))
        if entry is None:
            raise HTTPException(status_code=404, detail="Entry not found.")
        return _entry_detail(entry, app.state.settings.day_boundary_hour)

    @app.post("/entries", response_model=Entry, status_code=201)
    def create_entry(request: EntryCreate) -> Entry:
        entry = Entry(
            **request.model_dump(),
            created_at=_current_time().astimezone(timezone.utc),  # noqa: UP017
        )
        try:
            saved = save_entry(entry, Path(app.state.settings.journals_dir))
        except OSError as error:
            logger.exception("Could not save Entry %s.", entry.id)
            raise HTTPException(
                status_code=500,
                detail="The Entry could not be saved to the journal.",
            ) from error
        app.state.entry_index.add(saved)
        _mark_entry_week_outdated(saved)
        return saved

    @app.patch("/entries/{entry_id}", response_model=EntryDetail)
    def edit_entry(entry_id: UUID, request: EntryUpdate) -> EntryDetail:
        try:
            updated = update_entry(
                entry_id,
                request,
                Path(app.state.settings.journals_dir),
            )
        except OSError as error:
            logger.exception("Could not update Entry %s.", entry_id)
            raise HTTPException(
                status_code=500,
                detail="The Entry could not be updated in the journal.",
            ) from error
        if updated is None:
            raise HTTPException(status_code=404, detail="Entry not found.")
        app.state.entry_index.add(updated)
        _mark_entry_week_outdated(updated)
        return _entry_detail(updated, app.state.settings.day_boundary_hour)

    @app.post("/entries/{entry_id}/reprocess", response_model=Draft)
    def reprocess_entry(entry_id: UUID) -> Draft | JSONResponse:
        entry = load_entry(entry_id, Path(app.state.settings.journals_dir))
        if entry is None:
            raise HTTPException(status_code=404, detail="Entry not found.")
        return _run_processing(
            entry.raw_transcript,
            app.state.settings,
            existing_tags=app.state.entry_index.preferred_tags(),
            prompt=entry.prompt,
            endpoint=f"/entries/{entry_id}/reprocess",
            transport=app.state.llm_transport,
        )

    @app.delete("/entries/{entry_id}")
    def remove_entry(entry_id: UUID) -> dict[str, str]:
        journals_dir = Path(app.state.settings.journals_dir)
        existing = load_entry(entry_id, journals_dir)
        try:
            trashed_path = delete_entry(entry_id, journals_dir)
        except OSError as error:
            logger.exception("Could not delete Entry %s.", entry_id)
            raise HTTPException(
                status_code=500,
                detail="The Entry could not be moved to the journal trash.",
            ) from error
        if trashed_path is None:
            raise HTTPException(status_code=404, detail="Entry not found.")
        app.state.entry_index.remove(entry_id)
        if existing is not None:
            _mark_entry_week_outdated(existing)
        return {"id": str(entry_id), "status": "deleted"}

    frontend_dir = Path(__file__).resolve().parent.parent / "frontend"
    app.mount("/", StaticFiles(directory=frontend_dir, html=True), name="frontend")

    return app


def _run_processing(
    transcript: str,
    settings: Settings,
    *,
    existing_tags: list[str],
    prompt: str | None = None,
    endpoint: str,
    transport: httpx.BaseTransport | None = None,
) -> Draft | JSONResponse:
    kwargs: dict = {"existing_tags": existing_tags}
    if prompt is not None:
        kwargs["prompt"] = prompt
    if transport is not None:
        kwargs["transport"] = transport
    try:
        return process_transcript(transcript, settings, **kwargs)
    except tuple(_PROCESS_ERRORS) as error:
        status, code, message = _PROCESS_ERRORS[type(error)]
        logger.error("%s failed with %s: %s", endpoint, code, error)
        return error_response(
            status,
            code=code,
            message=message,
            retryable=True,
        )


def _current_time() -> datetime:
    return datetime.now(timezone.utc)  # noqa: UP017


def _attachment_response(content: bytes, media_type: str, filename: str) -> Response:
    return Response(
        content=content,
        media_type=media_type,
        headers={"Content-Disposition": f'attachment; filename="{filename}"'},
    )


def _entry_detail(entry: Entry, day_boundary_hour: int) -> EntryDetail:
    return EntryDetail(
        **entry.model_dump(),
        journal_day=journal_day_for(entry.created_at, day_boundary_hour),
    )


async def _read_upload_bounded(upload: UploadFile, *, max_bytes: int) -> bytes:
    """Read an uploaded Recording in chunks, rejecting payloads over ``max_bytes``."""

    chunks: list[bytes] = []
    total = 0
    while True:
        chunk = await upload.read(_UPLOAD_CHUNK_BYTES)
        if not chunk:
            break
        total += len(chunk)
        if total > max_bytes:
            raise HTTPException(
                status_code=413,
                detail="The uploaded recording exceeds the maximum allowed file size.",
            )
        chunks.append(chunk)
    return b"".join(chunks)


def _safe_recording_suffix(filename: str | None) -> str:
    raw_suffix = Path(filename or "").suffix.lower()
    if _SAFE_RECORDING_SUFFIX.fullmatch(raw_suffix):
        return raw_suffix
    return ".webm"


def _discard(audio_path: str) -> None:
    try:
        os.remove(audio_path)
    except OSError:
        logger.warning("Could not delete temporary recording at %s", audio_path)


app = create_app()
