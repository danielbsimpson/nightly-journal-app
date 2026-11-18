"""Tests for the HTTP contract: ``GET /health``, ``POST /transcribe``, and
``POST /process``.

The Whisper model and llama-server are external boundaries. The model is injected
as a fake Transcriber via ``app.state``; llama-server's probe and processing
client are replaced with stubs. The temp-file lifecycle is exercised against the
real filesystem through the endpoint.
"""

from __future__ import annotations

import json
import os

from fastapi.testclient import TestClient

from backend import llm, main, stt
from backend.config import Settings
from backend.models import Draft


class _FakeTranscriber:
    def __init__(self, *, device="cpu", result=None, error=None):
        self.device = device
        self._result = result
        self._error = error
        self.last_path = None

    def transcribe(self, audio_path):
        self.last_path = audio_path
        if self._error is not None:
            raise self._error
        return self._result


def _client(monkeypatch, *, transcriber, llm_ready=True, settings=None):
    settings = settings or Settings()
    monkeypatch.setattr(main, "check_llama_server", lambda *args, **kwargs: llm_ready)
    app = main.create_app(settings)
    app.state.transcriber = transcriber
    return TestClient(app)


def _audio_upload(content: bytes = b"fake-audio-bytes"):
    return {"audio": ("recording.webm", content, "audio/webm")}


# ─── GET /health ────────────────────────────────────────────────────────

def test_health_is_ready_when_model_and_llm_server_are_up(monkeypatch):
    client = _client(
        monkeypatch,
        transcriber=_FakeTranscriber(device="cuda"),
        llm_ready=True,
    )

    response = client.get("/health")

    assert response.status_code == 200
    body = response.json()
    assert body["status"] == "ready"
    assert body["transcription"] == {"ready": True, "device": "cuda"}
    assert body["processing"] == {"ready": True}


def test_health_is_degraded_when_llm_server_is_down(monkeypatch):
    client = _client(
        monkeypatch,
        transcriber=_FakeTranscriber(device="cpu"),
        llm_ready=False,
    )

    response = client.get("/health")

    assert response.status_code == 200
    body = response.json()
    assert body["status"] == "degraded"
    assert body["transcription"]["ready"] is True
    assert body["processing"]["ready"] is False


def test_health_stays_responsive_when_the_model_failed_to_load(monkeypatch):
    client = _client(monkeypatch, transcriber=None, llm_ready=True)

    response = client.get("/health")

    assert response.status_code == 200
    body = response.json()
    assert body["status"] == "degraded"
    assert body["transcription"] == {"ready": False, "device": None}
    assert body["processing"]["ready"] is True


# ─── POST /transcribe ───────────────────────────────────────────────────

def test_transcribe_returns_transcript_and_measured_duration(monkeypatch):
    result = stt.TranscriptionResult(transcript="Hello there.", audio_duration_seconds=4.2)
    client = _client(monkeypatch, transcriber=_FakeTranscriber(result=result))

    response = client.post("/transcribe", files=_audio_upload())

    assert response.status_code == 200
    assert response.json() == {"transcript": "Hello there.", "audio_duration_seconds": 4.2}


def test_transcribe_deletes_the_recording_by_default(monkeypatch):
    transcriber = _FakeTranscriber(
        result=stt.TranscriptionResult("A quiet evening.", 3.0)
    )
    client = _client(monkeypatch, transcriber=transcriber)

    client.post("/transcribe", files=_audio_upload())

    assert transcriber.last_path is not None
    assert not os.path.exists(transcriber.last_path)


def test_transcribe_retains_the_recording_when_configured(monkeypatch):
    transcriber = _FakeTranscriber(
        result=stt.TranscriptionResult("A quiet evening.", 3.0)
    )
    client = _client(
        monkeypatch,
        transcriber=transcriber,
        settings=Settings(retain_audio=True),
    )

    try:
        client.post("/transcribe", files=_audio_upload())
        assert transcriber.last_path is not None
        assert os.path.exists(transcriber.last_path)
    finally:
        if transcriber.last_path and os.path.exists(transcriber.last_path):
            os.remove(transcriber.last_path)


def test_transcribe_is_unavailable_without_a_loaded_model(monkeypatch):
    client = _client(monkeypatch, transcriber=None)

    response = client.post("/transcribe", files=_audio_upload())

    assert response.status_code == 503


def test_transcribe_rejects_audio_under_the_minimum(monkeypatch):
    transcriber = _FakeTranscriber(error=stt.AudioTooShortError(1.0, 2.0))
    client = _client(monkeypatch, transcriber=transcriber)

    response = client.post("/transcribe", files=_audio_upload())

    assert response.status_code == 422


def test_transcribe_rejects_empty_transcripts(monkeypatch):
    transcriber = _FakeTranscriber(error=stt.EmptyTranscriptError(5.0))
    client = _client(monkeypatch, transcriber=transcriber)

    response = client.post("/transcribe", files=_audio_upload())

    assert response.status_code == 422


def test_transcribe_rejects_undecodable_audio(monkeypatch):
    transcriber = _FakeTranscriber(error=stt.UnreadableAudioError())
    client = _client(monkeypatch, transcriber=transcriber)

    response = client.post("/transcribe", files=_audio_upload())

    assert response.status_code == 422


# ─── POST /process ──────────────────────────────────────────────────────

SAMPLE_DRAFT = Draft(
    title="A Tough Day Redeemed by an Evening Run",
    summary="Work felt overwhelming. An evening run helped reset mentally.",
    mood="reflective",
    tags=["work", "exercise", "wellbeing"],
    action_items=["Block focus time tomorrow morning"],
)


def _process_client(monkeypatch, *, draft=None, error=None):
    calls = []

    def fake_process_transcript(transcript, settings, *, existing_tags=(), **kwargs):
        calls.append({"transcript": transcript, "existing_tags": list(existing_tags)})
        if error is not None:
            raise error
        return draft

    monkeypatch.setattr(main, "process_transcript", fake_process_transcript)
    client = _client(monkeypatch, transcriber=_FakeTranscriber())
    return client, calls


def test_process_returns_a_draft_and_never_touches_disk(monkeypatch):
    client, calls = _process_client(monkeypatch, draft=SAMPLE_DRAFT)

    response = client.post("/process", json={"transcript": "Today was tough..."})

    assert response.status_code == 200
    assert response.json() == {
        "title": SAMPLE_DRAFT.title,
        "summary": SAMPLE_DRAFT.summary,
        "mood": "reflective",
        "tags": ["work", "exercise", "wellbeing"],
        "action_items": ["Block focus time tomorrow morning"],
    }
    assert calls[0]["transcript"] == "Today was tough..."


def test_process_passes_existing_tags_as_preferred_vocabulary(monkeypatch):
    client, calls = _process_client(monkeypatch, draft=SAMPLE_DRAFT)

    client.post(
        "/process",
        json={"transcript": "Today was tough...", "existing_tags": ["work", "health"]},
    )

    assert calls[0]["existing_tags"] == ["work", "health"]


def test_process_rejects_an_empty_transcript(monkeypatch):
    client, calls = _process_client(monkeypatch, draft=SAMPLE_DRAFT)

    response = client.post("/process", json={"transcript": "   "})

    assert response.status_code == 422
    assert calls == []


def _assert_error_envelope(response, status, code):
    assert response.status_code == status
    body = response.json()
    assert body["error"]["code"] == code
    assert body["error"]["retryable"] is True
    assert body["error"]["message"]


def test_process_maps_unavailable_to_503(monkeypatch):
    client, _ = _process_client(monkeypatch, error=llm.LLMUnavailableError("down"))

    response = client.post("/process", json={"transcript": "Today was tough..."})

    _assert_error_envelope(response, 503, "LLM_UNAVAILABLE")


def test_process_maps_invalid_output_to_502(monkeypatch):
    client, _ = _process_client(monkeypatch, error=llm.ProcessingFailedError("bad json"))

    response = client.post("/process", json={"transcript": "Today was tough..."})

    _assert_error_envelope(response, 502, "PROCESSING_FAILED")


def test_process_maps_deadline_to_504(monkeypatch):
    client, _ = _process_client(monkeypatch, error=llm.ProcessingTimeoutError("too slow"))

    response = client.post("/process", json={"transcript": "Today was tough..."})

    _assert_error_envelope(response, 504, "PROCESSING_TIMEOUT")


def test_process_never_leaks_raw_provider_errors(monkeypatch):
    client, _ = _process_client(
        monkeypatch,
        error=llm.LLMUnavailableError("CUDA error 999 at ggml-cuda.cu:123: secret trace"),
    )

    response = client.post("/process", json={"transcript": "Today was tough..."})

    assert "ggml-cuda" not in response.text


ENTRY_PAYLOAD = {
    "title": "A Quiet Evening",
    "summary": "I took time to reflect on the day.",
    "mood": "reflective",
    "tags": ["reflection", "work", "rest"],
    "action_items": [],
    "raw_transcript": "I took time to reflect on the day.",
    "audio_duration_seconds": 12.5,
}


def test_create_entry_persists_a_complete_entry_in_an_isolated_journal(
    monkeypatch, tmp_path
):
    journals_dir = tmp_path / "journal"
    client = _client(
        monkeypatch,
        transcriber=_FakeTranscriber(),
        settings=Settings(journals_dir=str(journals_dir)),
    )

    response = client.post("/entries", json=ENTRY_PAYLOAD)

    assert response.status_code == 201
    entry = response.json()
    assert entry["id"]
    assert entry["created_at"].endswith("Z")
    assert entry["edited_at"] is None
    assert entry["raw_transcript"] == ENTRY_PAYLOAD["raw_transcript"]
    assert entry["audio_duration_seconds"] == ENTRY_PAYLOAD["audio_duration_seconds"]
    saved_files = list(journals_dir.glob("*.json"))
    assert len(saved_files) == 1
    assert saved_files[0].name.startswith("20")  # UTC creation date
    assert "_a-quiet-evening_" in saved_files[0].name
    assert saved_files[0].name.endswith(f"_{entry['id'][:8]}.json")
    assert json.loads(saved_files[0].read_text(encoding="utf-8")) == entry
    assert (journals_dir / ".trash").is_dir()


def test_create_entry_rejects_invalid_input_without_persisting(
    monkeypatch, tmp_path
):
    journals_dir = tmp_path / "journal"
    client = _client(
        monkeypatch,
        transcriber=_FakeTranscriber(),
        settings=Settings(journals_dir=str(journals_dir)),
    )

    response = client.post(
        "/entries",
        json={**ENTRY_PAYLOAD, "mood": "unknown", "audio_duration_seconds": 0},
    )

    assert response.status_code == 422
    assert not journals_dir.exists()


def test_create_entry_rejects_blank_transcript(monkeypatch, tmp_path):
    journals_dir = tmp_path / "journal"
    client = _client(
        monkeypatch,
        transcriber=_FakeTranscriber(),
        settings=Settings(journals_dir=str(journals_dir)),
    )

    response = client.post("/entries", json={**ENTRY_PAYLOAD, "raw_transcript": "  "})

    assert response.status_code == 422
    assert not journals_dir.exists()


def test_startup_creates_journal_and_trash_directories(monkeypatch, tmp_path):
    journals_dir = tmp_path / "journal"
    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    client = _client(
        monkeypatch,
        transcriber=None,
        settings=Settings(journals_dir=str(journals_dir)),
    )

    with client:
        assert client.get("/health").status_code == 200

    assert journals_dir.is_dir()
    assert (journals_dir / ".trash").is_dir()


def test_root_serves_the_frontend_from_the_api_origin(monkeypatch):
    client = _client(monkeypatch, transcriber=_FakeTranscriber())

    response = client.get("/")

    assert response.status_code == 200
    assert "Nightly Journal" in response.text
