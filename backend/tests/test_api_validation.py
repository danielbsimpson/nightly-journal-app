"""Validation and Author-safe error-handling tests across every API endpoint."""

from __future__ import annotations

from uuid import uuid4

import pytest
from fastapi.testclient import TestClient

from backend import main, stt
from backend.config import Settings

VALID_ENTRY_PAYLOAD = {
    "title": "A Quiet Evening",
    "summary": "I took time to reflect on the day.",
    "mood": "reflective",
    "tags": ["reflection", "work", "rest"],
    "action_items": ["Take a walk tomorrow"],
    "raw_transcript": "I took time to reflect on the day.",
    "audio_duration_seconds": 12.5,
}


class _FakeTranscriber:
    def __init__(self, *, device: str = "cpu", result=None, error=None) -> None:
        self.device = device
        self._result = result
        self._error = error

    def transcribe(self, audio_path):
        if self._error is not None:
            raise self._error
        return self._result


def _make_client(
    monkeypatch,
    tmp_path,
    *,
    transcriber=None,
    llm_ready: bool = True,
    settings: Settings | None = None,
    raise_server_exceptions: bool = True,
) -> TestClient:
    effective_settings = settings or Settings(journals_dir=str(tmp_path / "journal"))
    monkeypatch.setattr(main, "check_llama_server", lambda *args, **kwargs: llm_ready)
    app = main.create_app(effective_settings)
    app.state.transcriber = transcriber
    return TestClient(app, raise_server_exceptions=raise_server_exceptions)


def _assert_structured_error(
    response,
    *,
    status_code: int,
    code: str,
    retryable: bool,
) -> dict:
    assert response.status_code == status_code
    body = response.json()
    assert "error" in body
    err = body["error"]
    assert err["code"] == code
    assert isinstance(err["message"], str) and err["message"].strip()
    assert err["retryable"] is retryable
    return body


# ─── Structured Author-safe error envelope ──────────────────────────────


def test_not_found_returns_structured_author_safe_error(monkeypatch, tmp_path):
    client = _make_client(monkeypatch, tmp_path, transcriber=_FakeTranscriber())

    response = client.get(f"/entries/{uuid4()}")

    body = _assert_structured_error(
        response,
        status_code=404,
        code="NOT_FOUND",
        retryable=False,
    )
    assert "Entry not found" in body["error"]["message"]


def test_method_not_allowed_returns_structured_error(monkeypatch, tmp_path):
    client = _make_client(monkeypatch, tmp_path, transcriber=_FakeTranscriber())

    response = client.delete("/health")

    _assert_structured_error(
        response,
        status_code=405,
        code="METHOD_NOT_ALLOWED",
        retryable=False,
    )


def test_validation_error_returns_structured_fields_without_leaking_input(
    monkeypatch, tmp_path
):
    client = _make_client(monkeypatch, tmp_path, transcriber=_FakeTranscriber())
    secret_marker = "PRIVATE_SENSITIVE_INPUT_MARKER_999"

    response = client.post(
        "/entries",
        json={**VALID_ENTRY_PAYLOAD, "mood": secret_marker},
    )

    body = _assert_structured_error(
        response,
        status_code=422,
        code="VALIDATION_ERROR",
        retryable=False,
    )
    assert "fields" in body["error"]
    assert any(item["field"] == "mood" for item in body["error"]["fields"])
    assert secret_marker not in response.text
    assert "pydantic" not in response.text.lower()


def test_malformed_json_body_returns_structured_422(monkeypatch, tmp_path):
    client = _make_client(monkeypatch, tmp_path, transcriber=_FakeTranscriber())

    response = client.post(
        "/process",
        content=b"{not valid json",
        headers={"Content-Type": "application/json"},
    )

    body = _assert_structured_error(
        response,
        status_code=422,
        code="VALIDATION_ERROR",
        retryable=False,
    )
    assert "json" in body["error"]["message"].lower()


def test_unhandled_server_exception_never_leaks_traceback_or_internals(
    monkeypatch, tmp_path
):
    transcriber = _FakeTranscriber(
        error=RuntimeError("CUDA out of memory at /internal/secret/path.cu:42")
    )
    client = _make_client(
        monkeypatch,
        tmp_path,
        transcriber=transcriber,
        raise_server_exceptions=False,
    )

    response = client.post(
        "/transcribe",
        files={"audio": ("recording.webm", b"fake-audio", "audio/webm")},
    )

    _assert_structured_error(
        response,
        status_code=500,
        code="INTERNAL_ERROR",
        retryable=True,
    )
    assert "CUDA" not in response.text
    assert "secret/path" not in response.text
    assert "Traceback" not in response.text


def test_transcribe_service_unavailable_returns_structured_503(monkeypatch, tmp_path):
    client = _make_client(monkeypatch, tmp_path, transcriber=None)

    response = client.post(
        "/transcribe",
        files={"audio": ("recording.webm", b"fake-audio", "audio/webm")},
    )

    _assert_structured_error(
        response,
        status_code=503,
        code="SERVICE_UNAVAILABLE",
        retryable=True,
    )


def test_transcribe_audio_too_long_returns_structured_413(monkeypatch, tmp_path):
    client = _make_client(
        monkeypatch,
        tmp_path,
        transcriber=_FakeTranscriber(error=stt.AudioTooLongError(615.0, 600.0)),
    )

    response = client.post(
        "/transcribe",
        files={"audio": ("recording.webm", b"fake-audio", "audio/webm")},
    )

    _assert_structured_error(
        response,
        status_code=413,
        code="PAYLOAD_TOO_LARGE",
        retryable=False,
    )


# ─── Malformed IDs & invalid enum values ────────────────────────────────


@pytest.mark.parametrize(
    ("method", "path", "kwargs"),
    [
        ("GET", "/entries/not-a-uuid", {}),
        ("PATCH", "/entries/not-a-uuid", {"json": {"title": "Updated"}}),
        ("DELETE", "/entries/not-a-uuid", {}),
        ("POST", "/entries/not-a-uuid/reprocess", {}),
        ("GET", "/entries/not-a-uuid/export", {}),
    ],
)
def test_malformed_entry_id_rejected_with_structured_422(
    monkeypatch, tmp_path, method, path, kwargs
):
    client = _make_client(monkeypatch, tmp_path, transcriber=_FakeTranscriber())

    response = client.request(method, path, **kwargs)

    body = _assert_structured_error(
        response,
        status_code=422,
        code="VALIDATION_ERROR",
        retryable=False,
    )
    assert any(item["field"] == "entry_id" for item in body["error"]["fields"])


@pytest.mark.parametrize(
    "path",
    [
        "/export?format=xml",
        f"/entries/{uuid4()}/export?format=docx",
    ],
)
def test_invalid_export_format_enum_returns_structured_422(monkeypatch, tmp_path, path):
    client = _make_client(monkeypatch, tmp_path, transcriber=_FakeTranscriber())

    response = client.get(path)

    body = _assert_structured_error(
        response,
        status_code=422,
        code="VALIDATION_ERROR",
        retryable=False,
    )
    assert any(item["field"] == "format" for item in body["error"]["fields"])


# ─── Query parameter validation ─────────────────────────────────────────


def test_list_entries_rejects_oversized_query_and_tag_parameters(monkeypatch, tmp_path):
    client = _make_client(monkeypatch, tmp_path, transcriber=_FakeTranscriber())

    q_response = client.get("/entries", params={"q": "a" * 201})
    q_body = _assert_structured_error(
        q_response,
        status_code=422,
        code="VALIDATION_ERROR",
        retryable=False,
    )
    assert any(item["field"] == "q" for item in q_body["error"]["fields"])

    tag_response = client.get("/entries", params={"tag": "t" * 65})
    tag_body = _assert_structured_error(
        tag_response,
        status_code=422,
        code="VALIDATION_ERROR",
        retryable=False,
    )
    assert any(item["field"] == "tag" for item in tag_body["error"]["fields"])


# ─── Empty, blank, extra, and oversized payloads ────────────────────────


def test_transcribe_rejects_empty_audio_and_missing_file(monkeypatch, tmp_path):
    client = _make_client(monkeypatch, tmp_path, transcriber=_FakeTranscriber())

    empty_resp = client.post(
        "/transcribe",
        files={"audio": ("recording.webm", b"", "audio/webm")},
    )
    _assert_structured_error(
        empty_resp,
        status_code=422,
        code="VALIDATION_ERROR",
        retryable=False,
    )

    missing_resp = client.post("/transcribe")
    _assert_structured_error(
        missing_resp,
        status_code=422,
        code="VALIDATION_ERROR",
        retryable=False,
    )


def test_transcribe_rejects_oversized_audio_upload_with_413(monkeypatch, tmp_path):
    settings = Settings(
        journals_dir=str(tmp_path / "journal"),
        max_recording_upload_bytes=128,
    )
    client = _make_client(
        monkeypatch,
        tmp_path,
        transcriber=_FakeTranscriber(
            result=stt.TranscriptionResult("Should not run.", 3.0)
        ),
        settings=settings,
    )

    response = client.post(
        "/transcribe",
        files={"audio": ("recording.webm", b"x" * 256, "audio/webm")},
    )

    _assert_structured_error(
        response,
        status_code=413,
        code="PAYLOAD_TOO_LARGE",
        retryable=False,
    )


def test_transcribe_sanitizes_unusual_filename_suffix(monkeypatch, tmp_path):
    transcriber = _FakeTranscriber(
        result=stt.TranscriptionResult("Clean transcript.", 3.5)
    )
    client = _make_client(monkeypatch, tmp_path, transcriber=transcriber)

    response = client.post(
        "/transcribe",
        files={"audio": ("../../odd.bad ext/name", b"audio-bytes", "audio/webm")},
    )

    assert response.status_code == 200
    assert response.json()["transcript"] == "Clean transcript."


def test_process_rejects_extra_fields_blank_tags_and_oversized_transcript(
    monkeypatch, tmp_path
):
    client = _make_client(monkeypatch, tmp_path, transcriber=_FakeTranscriber())

    extra_resp = client.post(
        "/process",
        json={"transcript": "Valid text.", "unexpected_field": True},
    )
    _assert_structured_error(
        extra_resp,
        status_code=422,
        code="VALIDATION_ERROR",
        retryable=False,
    )

    blank_tag_resp = client.post(
        "/process",
        json={"transcript": "Valid text.", "existing_tags": ["work", "   "]},
    )
    _assert_structured_error(
        blank_tag_resp,
        status_code=422,
        code="VALIDATION_ERROR",
        retryable=False,
    )

    long_tag_resp = client.post(
        "/process",
        json={"transcript": "Valid text.", "existing_tags": ["a" * 65]},
    )
    _assert_structured_error(
        long_tag_resp,
        status_code=422,
        code="VALIDATION_ERROR",
        retryable=False,
    )

    long_transcript_resp = client.post(
        "/process",
        json={"transcript": "w" * 100_001},
    )
    _assert_structured_error(
        long_transcript_resp,
        status_code=422,
        code="VALIDATION_ERROR",
        retryable=False,
    )


def test_json_endpoints_reject_oversized_request_body_with_413(monkeypatch, tmp_path):
    settings = Settings(
        journals_dir=str(tmp_path / "journal"),
        max_json_body_bytes=256,
    )
    client = _make_client(
        monkeypatch,
        tmp_path,
        transcriber=_FakeTranscriber(),
        settings=settings,
    )

    process_resp = client.post("/process", json={"transcript": "a" * 400})
    _assert_structured_error(
        process_resp,
        status_code=413,
        code="PAYLOAD_TOO_LARGE",
        retryable=False,
    )

    create_resp = client.post(
        "/entries",
        json={**VALID_ENTRY_PAYLOAD, "summary": "s" * 400},
    )
    _assert_structured_error(
        create_resp,
        status_code=413,
        code="PAYLOAD_TOO_LARGE",
        retryable=False,
    )

    patch_resp = client.patch(
        f"/entries/{uuid4()}",
        json={"summary": "s" * 400},
    )
    _assert_structured_error(
        patch_resp,
        status_code=413,
        code="PAYLOAD_TOO_LARGE",
        retryable=False,
    )

    bad_len_resp = client.post(
        "/process",
        content=b'{"transcript": "hello"}',
        headers={"Content-Type": "application/json", "Content-Length": "not-a-number"},
    )
    _assert_structured_error(
        bad_len_resp,
        status_code=400,
        code="BAD_REQUEST",
        retryable=False,
    )

    def _chunked_body():
        yield b'{"transcript": "'
        yield b"a" * 300
        yield b'"}'

    chunked_resp = client.post(
        "/process",
        content=_chunked_body(),
        headers={"Content-Type": "application/json"},
    )
    _assert_structured_error(
        chunked_resp,
        status_code=413,
        code="PAYLOAD_TOO_LARGE",
        retryable=False,
    )


@pytest.mark.parametrize(
    "overrides",
    [
        {"tags": ["work", "   ", "rest"]},
        {"tags": ["work", "rest", "a" * 65]},
        {"action_items": ["   "]},
        {"action_items": ["a" * 501]},
        {"action_items": [f"item {i}" for i in range(51)]},
        {"title": "t" * 301},
        {"summary": "s" * 20_001},
        {"raw_transcript": "r" * 100_001},
        {"audio_duration_seconds": 601.0},
        {"id": str(uuid4())},
    ],
)
def test_create_entry_rejects_invalid_and_oversized_fields(
    monkeypatch, tmp_path, overrides
):
    client = _make_client(monkeypatch, tmp_path, transcriber=_FakeTranscriber())

    response = client.post("/entries", json={**VALID_ENTRY_PAYLOAD, **overrides})

    _assert_structured_error(
        response,
        status_code=422,
        code="VALIDATION_ERROR",
        retryable=False,
    )


@pytest.mark.parametrize(
    "patch_payload",
    [
        {},
        {"title": "t" * 301},
        {"summary": "s" * 20_001},
        {"tags": ["work", "rest", "a" * 65]},
        {"action_items": ["a" * 501]},
        {"action_items": [f"item {i}" for i in range(51)]},
        {"mood": "ecstatic"},
    ],
)
def test_patch_entry_rejects_invalid_and_oversized_fields(
    monkeypatch, tmp_path, patch_payload
):
    client = _make_client(monkeypatch, tmp_path, transcriber=_FakeTranscriber())
    created = client.post("/entries", json=VALID_ENTRY_PAYLOAD).json()

    response = client.patch(f"/entries/{created['id']}", json=patch_payload)

    _assert_structured_error(
        response,
        status_code=422,
        code="VALIDATION_ERROR",
        retryable=False,
    )
