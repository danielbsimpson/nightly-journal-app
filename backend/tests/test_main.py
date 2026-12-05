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
from datetime import datetime, timezone
from uuid import uuid4

from fastapi.testclient import TestClient

from backend import llm, main, stt
from backend.config import Settings
from backend.models import Draft

_UTC = timezone.utc  # noqa: UP017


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


# ─── GET /entries & GET /entries/{id} ───────────────────────────────────

def _write_entry_file(journals_dir, *, created_at, title, mood="reflective", tags=None, filename=None):
    journals_dir.mkdir(parents=True, exist_ok=True)
    entry_id = uuid4()
    entry_data = {
        "id": str(entry_id),
        "created_at": created_at.astimezone(_UTC).isoformat().replace("+00:00", "Z"),
        "edited_at": None,
        "title": title,
        "summary": f"Summary for {title}.",
        "mood": mood,
        "tags": tags or ["reflection", "work", "rest"],
        "action_items": ["Follow up tomorrow"],
        "raw_transcript": f"Verbatim words for {title}.",
        "audio_duration_seconds": 18.5,
    }
    name = filename or f"{created_at:%Y-%m-%d}_entry_{str(entry_id)[:8]}.json"
    (journals_dir / name).write_text(json.dumps(entry_data, indent=2), encoding="utf-8")
    return entry_data


def test_startup_rebuilds_index_and_lists_entry_metadata_newest_first(
    monkeypatch, tmp_path
):
    journals_dir = tmp_path / "journal"
    older = _write_entry_file(
        journals_dir,
        created_at=datetime(2026, 11, 16, 20, 0, tzinfo=_UTC),
        title="Earlier Reflection",
        mood="grateful",
        tags=["gratitude", "family", "evening"],
    )
    newer = _write_entry_file(
        journals_dir,
        created_at=datetime(2026, 11, 17, 21, 30, tzinfo=_UTC),
        title="Later Reflection",
        mood="anxious",
        tags=["work", "focus", "sleep"],
    )
    _write_entry_file(
        journals_dir / ".trash",
        created_at=datetime(2026, 11, 18, 12, 0, tzinfo=_UTC),
        title="Trashed Reflection",
    )

    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    client = _client(
        monkeypatch,
        transcriber=None,
        settings=Settings(journals_dir=str(journals_dir)),
    )

    with client:
        response = client.get("/entries")

    assert response.status_code == 200
    items = response.json()
    assert [item["id"] for item in items] == [newer["id"], older["id"]]
    assert items[0]["title"] == "Later Reflection"
    assert items[0]["mood"] == "anxious"
    assert items[0]["valence"] == -1
    assert items[0]["tags"] == ["work", "focus", "sleep"]
    assert items[0]["journal_day"]
    assert "raw_transcript" not in items[0]
    assert "summary" not in items[0]
    assert "action_items" not in items[0]


def test_create_entry_updates_in_memory_index_for_listing(monkeypatch, tmp_path):
    journals_dir = tmp_path / "journal"
    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    client = _client(
        monkeypatch,
        transcriber=None,
        settings=Settings(journals_dir=str(journals_dir)),
    )

    with client:
        assert client.get("/entries").json() == []
        created = client.post("/entries", json=ENTRY_PAYLOAD).json()
        listed = client.get("/entries").json()

    assert len(listed) == 1
    assert listed[0]["id"] == created["id"]
    assert listed[0]["title"] == ENTRY_PAYLOAD["title"]
    assert "raw_transcript" not in listed[0]


def test_get_entry_resolves_full_entry_by_id_independent_of_filename_slug(
    monkeypatch, tmp_path
):
    journals_dir = tmp_path / "journal"
    entry_id = uuid4()
    created_at = datetime(2026, 11, 17, 22, 15, tzinfo=_UTC)
    entry_data = {
        "id": str(entry_id),
        "created_at": created_at.isoformat().replace("+00:00", "Z"),
        "edited_at": None,
        "title": "Renamed After Saving",
        "summary": "A clear summary of the evening.",
        "mood": "hopeful",
        "tags": ["clarity", "work", "evening"],
        "action_items": ["Sketch tomorrow's plan"],
        "raw_transcript": "These are the exact spoken words.",
        "audio_duration_seconds": 32.0,
    }
    journals_dir.mkdir(parents=True, exist_ok=True)
    drifted_file = journals_dir / f"2026-11-17_original-slug_{str(entry_id)[:8]}.json"
    drifted_file.write_text(json.dumps(entry_data, indent=2), encoding="utf-8")

    client = _client(
        monkeypatch,
        transcriber=_FakeTranscriber(),
        settings=Settings(journals_dir=str(journals_dir)),
    )

    response = client.get(f"/entries/{entry_id}")

    assert response.status_code == 200
    body = response.json()
    assert body["id"] == str(entry_id)
    assert body["title"] == "Renamed After Saving"
    assert body["raw_transcript"] == "These are the exact spoken words."
    assert body["summary"] == "A clear summary of the evening."
    assert body["action_items"] == ["Sketch tomorrow's plan"]
    assert body["valence"] == 1
    assert body["journal_day"]

    missing = client.get(f"/entries/{uuid4()}")
    assert missing.status_code == 404


def test_journal_day_buckets_0040_local_entry_to_previous_day_under_default_boundary(
    monkeypatch, tmp_path
):
    journals_dir = tmp_path / "journal"
    # Build timestamps in the host's local timezone so the test holds in any zone.
    late_night_local = datetime(2026, 11, 18, 0, 40).astimezone()
    after_boundary_local = datetime(2026, 11, 18, 4, 0).astimezone()

    late_entry = _write_entry_file(
        journals_dir,
        created_at=late_night_local,
        title="Late Night Thoughts",
    )
    morning_entry = _write_entry_file(
        journals_dir,
        created_at=after_boundary_local,
        title="Early Morning Start",
    )

    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    default_client = _client(
        monkeypatch,
        transcriber=None,
        settings=Settings(journals_dir=str(journals_dir), day_boundary_hour=4),
    )

    with default_client:
        items = default_client.get("/entries").json()
        detail = default_client.get(f"/entries/{late_entry['id']}").json()

    by_id = {item["id"]: item for item in items}
    assert by_id[late_entry["id"]]["journal_day"] == "2026-11-17"
    assert by_id[morning_entry["id"]]["journal_day"] == "2026-11-18"
    assert detail["journal_day"] == "2026-11-17"

    midnight_client = _client(
        monkeypatch,
        transcriber=None,
        settings=Settings(journals_dir=str(journals_dir), day_boundary_hour=0),
    )
    with midnight_client:
        re_bucketed = {
            item["id"]: item for item in midnight_client.get("/entries").json()
        }

    assert re_bucketed[late_entry["id"]]["journal_day"] == "2026-11-18"
    assert re_bucketed[morning_entry["id"]]["journal_day"] == "2026-11-18"


def test_startup_skips_corrupted_entry_files_when_rebuilding_index(
    monkeypatch, tmp_path
):
    journals_dir = tmp_path / "journal"
    valid = _write_entry_file(
        journals_dir,
        created_at=datetime(2026, 11, 17, 20, 0, tzinfo=_UTC),
        title="Valid Entry",
    )
    (journals_dir / "2026-11-17_corrupted_deadbeef.json").write_text(
        "{not valid json", encoding="utf-8"
    )

    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    client = _client(
        monkeypatch,
        transcriber=None,
        settings=Settings(journals_dir=str(journals_dir)),
    )

    with client:
        items = client.get("/entries").json()

    assert [item["id"] for item in items] == [valid["id"]]


# ─── DELETE /entries/{id} ───────────────────────────────────────────────

def test_delete_entry_moves_file_to_trash_and_updates_active_views(
    monkeypatch, tmp_path
):
    journals_dir = tmp_path / "journal"
    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    client = _client(
        monkeypatch,
        transcriber=None,
        settings=Settings(journals_dir=str(journals_dir)),
    )

    with client:
        first = client.post("/entries", json=ENTRY_PAYLOAD).json()
        second = client.post(
            "/entries",
            json={**ENTRY_PAYLOAD, "title": "Another Quiet Evening"},
        ).json()

        first_files = list(journals_dir.glob(f"*_{first['id'][:8]}.json"))
        assert len(first_files) == 1
        original_filename = first_files[0].name
        original_content = first_files[0].read_text(encoding="utf-8")

        response = client.delete(f"/entries/{first['id']}")

        assert response.status_code == 200
        assert response.json() == {"id": first["id"], "status": "deleted"}

        # File is moved to .trash rather than unlinked
        assert not (journals_dir / original_filename).exists()
        trashed_file = journals_dir / ".trash" / original_filename
        assert trashed_file.is_file()
        assert trashed_file.read_text(encoding="utf-8") == original_content

        # Disappears from active list (in-memory index) and detail results
        listed = client.get("/entries").json()
        assert [item["id"] for item in listed] == [second["id"]]
        assert client.get(f"/entries/{first['id']}").status_code == 404

        # Deleting the same Entry again returns 404
        assert client.delete(f"/entries/{first['id']}").status_code == 404


def test_delete_entry_returns_404_for_unknown_id(monkeypatch, tmp_path):
    journals_dir = tmp_path / "journal"
    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    client = _client(
        monkeypatch,
        transcriber=None,
        settings=Settings(journals_dir=str(journals_dir)),
    )

    with client:
        response = client.delete(f"/entries/{uuid4()}")

    assert response.status_code == 404


def test_delete_entry_does_not_overwrite_existing_file_in_trash(
    monkeypatch, tmp_path
):
    journals_dir = tmp_path / "journal"
    entry = _write_entry_file(
        journals_dir,
        created_at=datetime(2026, 11, 17, 20, 0, tzinfo=_UTC),
        title="Recovered Entry",
        filename="2026-11-17_recovered_11111111.json",
    )
    trash_dir = journals_dir / ".trash"
    trash_dir.mkdir(parents=True, exist_ok=True)
    prior_trash = trash_dir / "2026-11-17_recovered_11111111.json"
    prior_trash.write_text('{"previous": true}', encoding="utf-8")

    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    client = _client(
        monkeypatch,
        transcriber=None,
        settings=Settings(journals_dir=str(journals_dir)),
    )

    with client:
        response = client.delete(f"/entries/{entry['id']}")

    assert response.status_code == 200
    assert not (journals_dir / "2026-11-17_recovered_11111111.json").exists()
    assert prior_trash.read_text(encoding="utf-8") == '{"previous": true}'
    trashed_files = sorted(trash_dir.glob("2026-11-17_recovered_11111111*.json"))
    assert len(trashed_files) == 2
    moved = next(p for p in trashed_files if p != prior_trash)
    assert json.loads(moved.read_text(encoding="utf-8"))["id"] == entry["id"]
