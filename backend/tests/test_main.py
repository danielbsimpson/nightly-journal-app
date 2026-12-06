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

import pytest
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


# ─── PATCH /entries/{id} ────────────────────────────────────────────────

def test_patch_entry_updates_editable_fields_file_and_index_without_renaming(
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
        created = client.post("/entries", json=ENTRY_PAYLOAD).json()
        original_files = list(journals_dir.glob("*.json"))
        assert len(original_files) == 1
        original_path = original_files[0]

        patch_body = {
            "title": "Corrected Evening Reflection",
            "summary": "A revised summary with clearer phrasing.",
            "mood": "grateful",
            "tags": ["Gratitude", "Rest", "Evening"],
            "action_items": ["Take a walk tomorrow", "Write a thank-you note"],
        }
        response = client.patch(f"/entries/{created['id']}", json=patch_body)

        assert response.status_code == 200
        updated = response.json()
        assert updated["id"] == created["id"]
        assert updated["created_at"] == created["created_at"]
        assert updated["raw_transcript"] == ENTRY_PAYLOAD["raw_transcript"]
        assert updated["audio_duration_seconds"] == ENTRY_PAYLOAD["audio_duration_seconds"]
        assert updated["title"] == "Corrected Evening Reflection"
        assert updated["summary"] == "A revised summary with clearer phrasing."
        assert updated["mood"] == "grateful"
        assert updated["valence"] == 1
        assert updated["tags"] == ["gratitude", "rest", "evening"]
        assert updated["action_items"] == [
            "Take a walk tomorrow",
            "Write a thank-you note",
        ]
        assert updated["edited_at"] is not None
        assert updated["journal_day"]

        # File is updated in place without renaming even though Title changed (ADR 0001)
        current_files = list(journals_dir.glob("*.json"))
        assert current_files == [original_path]
        saved_on_disk = json.loads(original_path.read_text(encoding="utf-8"))
        assert saved_on_disk["title"] == "Corrected Evening Reflection"
        assert saved_on_disk["summary"] == "A revised summary with clearer phrasing."
        assert saved_on_disk["mood"] == "grateful"
        assert saved_on_disk["tags"] == ["gratitude", "rest", "evening"]
        assert saved_on_disk["action_items"] == [
            "Take a walk tomorrow",
            "Write a thank-you note",
        ]
        assert saved_on_disk["raw_transcript"] == ENTRY_PAYLOAD["raw_transcript"]
        assert saved_on_disk["edited_at"] == updated["edited_at"]

        # Derived in-memory index and GET detail reflect the edit
        listed = client.get("/entries").json()
        assert len(listed) == 1
        assert listed[0]["title"] == "Corrected Evening Reflection"
        assert listed[0]["mood"] == "grateful"
        assert listed[0]["valence"] == 1
        assert listed[0]["tags"] == ["gratitude", "rest", "evening"]
        assert listed[0]["edited_at"] == updated["edited_at"]

        detail = client.get(f"/entries/{created['id']}").json()
        assert detail == updated


def test_patch_entry_preserves_first_edit_timestamp_on_subsequent_edits(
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
        created = client.post("/entries", json=ENTRY_PAYLOAD).json()
        assert created["edited_at"] is None

        first_edit = client.patch(
            f"/entries/{created['id']}",
            json={"title": "First Correction"},
        )
        assert first_edit.status_code == 200
        first_edited_at = first_edit.json()["edited_at"]
        assert first_edited_at is not None

        second_edit = client.patch(
            f"/entries/{created['id']}",
            json={"summary": "Second correction to summary.", "action_items": []},
        )
        assert second_edit.status_code == 200
        second_body = second_edit.json()
        assert second_body["title"] == "First Correction"
        assert second_body["summary"] == "Second correction to summary."
        assert second_body["action_items"] == []
        assert second_body["edited_at"] == first_edited_at


@pytest.mark.parametrize(
    "forbidden_payload",
    [
        {"raw_transcript": "Rewritten transcript"},
        {"id": str(uuid4())},
        {"created_at": "2020-01-01T00:00:00Z"},
        {"audio_duration_seconds": 999.0},
        {"edited_at": "2020-01-01T00:00:00Z"},
        {"title": "Valid Title", "raw_transcript": "Sneaky transcript edit"},
    ],
)
def test_patch_entry_rejects_immutable_fields_without_modifying_entry(
    monkeypatch, tmp_path, forbidden_payload
):
    journals_dir = tmp_path / "journal"
    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    client = _client(
        monkeypatch,
        transcriber=None,
        settings=Settings(journals_dir=str(journals_dir)),
    )

    with client:
        created = client.post("/entries", json=ENTRY_PAYLOAD).json()
        entry_file = next(journals_dir.glob("*.json"))
        before_text = entry_file.read_text(encoding="utf-8")

        response = client.patch(f"/entries/{created['id']}", json=forbidden_payload)

        assert response.status_code == 422
        assert entry_file.read_text(encoding="utf-8") == before_text
        detail = client.get(f"/entries/{created['id']}").json()
        assert detail["title"] == ENTRY_PAYLOAD["title"]
        assert detail["raw_transcript"] == ENTRY_PAYLOAD["raw_transcript"]
        assert detail["edited_at"] is None


@pytest.mark.parametrize(
    "invalid_payload",
    [
        {},
        {"title": "   "},
        {"summary": ""},
        {"mood": "ecstatic"},
        {"tags": ["too", "few"]},
        {"tags": ["one", "two", "three", "four", "five", "six"]},
        {"tags": ["work", "   ", "focus"]},
        {"title": None},
    ],
)
def test_patch_entry_rejects_invalid_editable_values(
    monkeypatch, tmp_path, invalid_payload
):
    journals_dir = tmp_path / "journal"
    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    client = _client(
        monkeypatch,
        transcriber=None,
        settings=Settings(journals_dir=str(journals_dir)),
    )

    with client:
        created = client.post("/entries", json=ENTRY_PAYLOAD).json()
        response = client.patch(f"/entries/{created['id']}", json=invalid_payload)

    assert response.status_code == 422


def test_patch_entry_returns_404_for_unknown_id(monkeypatch, tmp_path):
    journals_dir = tmp_path / "journal"
    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    client = _client(
        monkeypatch,
        transcriber=None,
        settings=Settings(journals_dir=str(journals_dir)),
    )

    with client:
        response = client.patch(
            f"/entries/{uuid4()}",
            json={"title": "Missing Entry"},
        )

    assert response.status_code == 404


# ─── POST /entries/{id}/reprocess ───────────────────────────────────────

REPROCESSED_DRAFT = Draft(
    title="Fresh Perspective on a Quiet Evening",
    summary="Looking back, the evening felt calmer and more grounded than before.",
    mood="hopeful",
    tags=["clarity", "rest", "reflection"],
    action_items=["Keep tomorrow morning clear"],
)


def test_reprocess_entry_uses_saved_transcript_and_preferred_tags_without_overwriting(
    monkeypatch, tmp_path
):
    journals_dir = tmp_path / "journal"
    calls = []

    def fake_process_transcript(transcript, settings, *, existing_tags=(), **kwargs):
        calls.append({"transcript": transcript, "existing_tags": list(existing_tags)})
        return REPROCESSED_DRAFT

    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    monkeypatch.setattr(main, "process_transcript", fake_process_transcript)
    client = _client(
        monkeypatch,
        transcriber=None,
        settings=Settings(journals_dir=str(journals_dir)),
    )

    with client:
        first = client.post(
            "/entries",
            json={
                **ENTRY_PAYLOAD,
                "title": "Morning Walk",
                "tags": ["walking", "focus", "clarity"],
            },
        ).json()
        target = client.post(
            "/entries",
            json={
                **ENTRY_PAYLOAD,
                "title": "Evening Check-in",
                "tags": ["work", "rest", "reflection"],
                "raw_transcript": "Exact immutable spoken words from Tuesday night.",
            },
        ).json()
        # Hand-edit the target Entry before re-processing
        edited = client.patch(
            f"/entries/{target['id']}",
            json={
                "title": "Hand-Edited Title",
                "summary": "Carefully hand-edited summary.",
                "tags": ["clarity", "gratitude", "rest"],
            },
        ).json()

        target_file = next(journals_dir.glob(f"*_{target['id'][:8]}.json"))
        disk_before = target_file.read_text(encoding="utf-8")

        response = client.post(f"/entries/{target['id']}/reprocess")

        assert response.status_code == 200
        assert response.json() == {
            "title": REPROCESSED_DRAFT.title,
            "summary": REPROCESSED_DRAFT.summary,
            "mood": "hopeful",
            "tags": ["clarity", "rest", "reflection"],
            "action_items": ["Keep tomorrow morning clear"],
        }

        # Used saved immutable Transcript and current preferred Tags from the index
        assert len(calls) == 1
        assert calls[0]["transcript"] == "Exact immutable spoken words from Tuesday night."
        assert set(calls[0]["existing_tags"]) == {
            "clarity",
            "focus",
            "gratitude",
            "rest",
            "walking",
        }
        assert "work" not in calls[0]["existing_tags"]
        # Most frequent tag ("clarity", used in both Entries) is ranked first
        assert calls[0]["existing_tags"][0] == "clarity"

        # Saved Entry (including hand-edited fields and edited_at) is never overwritten
        assert target_file.read_text(encoding="utf-8") == disk_before
        detail_after = client.get(f"/entries/{target['id']}").json()
        assert detail_after == edited
        listed_ids = {item["id"] for item in client.get("/entries").json()}
        assert listed_ids == {first["id"], target["id"]}


def test_reprocess_entry_returns_404_for_unknown_id(monkeypatch, tmp_path):
    journals_dir = tmp_path / "journal"
    calls = []

    def fake_process_transcript(transcript, settings, *, existing_tags=(), **kwargs):
        calls.append(transcript)
        return REPROCESSED_DRAFT

    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    monkeypatch.setattr(main, "process_transcript", fake_process_transcript)
    client = _client(
        monkeypatch,
        transcriber=None,
        settings=Settings(journals_dir=str(journals_dir)),
    )

    with client:
        response = client.post(f"/entries/{uuid4()}/reprocess")

    assert response.status_code == 404
    assert calls == []


@pytest.mark.parametrize(
    ("error", "status", "code"),
    [
        (llm.LLMUnavailableError("down: secret cuda trace"), 503, "LLM_UNAVAILABLE"),
        (llm.ProcessingFailedError("bad json"), 502, "PROCESSING_FAILED"),
        (llm.ProcessingTimeoutError("too slow"), 504, "PROCESSING_TIMEOUT"),
    ],
)
def test_reprocess_entry_maps_processing_errors_without_modifying_entry(
    monkeypatch, tmp_path, error, status, code
):
    journals_dir = tmp_path / "journal"

    def fake_process_transcript(transcript, settings, *, existing_tags=(), **kwargs):
        raise error

    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    monkeypatch.setattr(main, "process_transcript", fake_process_transcript)
    client = _client(
        monkeypatch,
        transcriber=None,
        settings=Settings(journals_dir=str(journals_dir)),
    )

    with client:
        created = client.post("/entries", json=ENTRY_PAYLOAD).json()
        entry_file = next(journals_dir.glob(f"*_{created['id'][:8]}.json"))
        disk_before = entry_file.read_text(encoding="utf-8")

        response = client.post(f"/entries/{created['id']}/reprocess")

        _assert_error_envelope(response, status, code)
        assert "secret cuda trace" not in response.text
        assert entry_file.read_text(encoding="utf-8") == disk_before
        assert client.get(f"/entries/{created['id']}").json()["title"] == ENTRY_PAYLOAD["title"]


# ─── GET /entries search & tag filtering, GET /tags ─────────────────────

def test_entries_search_matches_titles_and_summaries_only(monkeypatch, tmp_path):
    journals_dir = tmp_path / "journal"
    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    client = _client(
        monkeypatch,
        transcriber=None,
        settings=Settings(journals_dir=str(journals_dir)),
    )

    with client:
        title_match = client.post(
            "/entries",
            json={
                **ENTRY_PAYLOAD,
                "title": "Evening Marathon Prep",
                "summary": "Felt steady during stretching.",
                "tags": ["running", "training", "health"],
                "raw_transcript": "Spoke about shoes.",
            },
        ).json()
        summary_match = client.post(
            "/entries",
            json={
                **ENTRY_PAYLOAD,
                "title": "Quiet Sunday",
                "summary": "Planned my autumn marathon training blocks over coffee.",
                "tags": ["planning", "coffee", "rest"],
                "raw_transcript": "Quiet morning at the kitchen table.",
            },
        ).json()
        transcript_only = client.post(
            "/entries",
            json={
                **ENTRY_PAYLOAD,
                "title": "Work Catch-up",
                "summary": "Wrapped up the release checklist.",
                "tags": ["work", "focus", "release"],
                "raw_transcript": "I briefly thought about a marathon but stayed at my desk.",
            },
        ).json()

        # Case-insensitive keyword search matches Title and Summary, not Transcript
        matched = client.get("/entries", params={"q": "MARATHON"}).json()
        assert {item["id"] for item in matched} == {title_match["id"], summary_match["id"]}

        # Multi-keyword query matches across Title + Summary
        multi = client.get("/entries", params={"q": "marathon stretching"}).json()
        assert [item["id"] for item in multi] == [title_match["id"]]

        # No results returns empty list
        assert client.get("/entries", params={"q": "astronomy"}).json() == []

        # Blank or omitted query restores full list
        full_blank = client.get("/entries", params={"q": "   "}).json()
        assert {item["id"] for item in full_blank} == {
            title_match["id"],
            summary_match["id"],
            transcript_only["id"],
        }


def test_entries_filter_by_tag_and_combine_with_search(monkeypatch, tmp_path):
    journals_dir = tmp_path / "journal"
    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    client = _client(
        monkeypatch,
        transcriber=None,
        settings=Settings(journals_dir=str(journals_dir)),
    )

    with client:
        run_work = client.post(
            "/entries",
            json={
                **ENTRY_PAYLOAD,
                "title": "Evening Run After Sprint",
                "summary": "Cleared my head after a long release day.",
                "tags": ["running", "work", "wellbeing"],
            },
        ).json()
        run_rest = client.post(
            "/entries",
            json={
                **ENTRY_PAYLOAD,
                "title": "Trail Run",
                "summary": "Easy miles in the park with friends.",
                "tags": ["running", "friends", "rest"],
            },
        ).json()
        work_only = client.post(
            "/entries",
            json={
                **ENTRY_PAYLOAD,
                "title": "Design Review",
                "summary": "Good feedback on the API contract.",
                "tags": ["work", "planning", "focus"],
            },
        ).json()

        # Tag filter is case-insensitive and matches exact Tag membership
        by_tag = client.get("/entries", params={"tag": "  RUNNING  "}).json()
        assert {item["id"] for item in by_tag} == {run_work["id"], run_rest["id"]}

        # Partial tag string does not match
        assert client.get("/entries", params={"tag": "run"}).json() == []

        # Combined search + tag narrows to intersection
        combined = client.get("/entries", params={"q": "release", "tag": "running"}).json()
        assert [item["id"] for item in combined] == [run_work["id"]]

        # Combined criteria with no overlap returns empty list
        assert client.get("/entries", params={"q": "park", "tag": "work"}).json() == []

        # Clearing filters returns all Entries
        cleared = client.get("/entries", params={"q": "", "tag": "   "}).json()
        assert {item["id"] for item in cleared} == {
            run_work["id"],
            run_rest["id"],
            work_only["id"],
        }

        # GET /tags returns active Tags ordered by frequency then alphabetically
        tags_response = client.get("/tags")
        assert tags_response.status_code == 200
        tags_list = tags_response.json()
        assert tags_list[:2] == ["running", "work"]
        assert set(tags_list) == {
            "running",
            "work",
            "wellbeing",
            "friends",
            "rest",
            "planning",
            "focus",
        }

        # Editing Summary/Tags updates search and tag filtering immediately
        client.patch(
            f"/entries/{work_only['id']}",
            json={
                "summary": "Discussed park trail routes for the weekend.",
                "tags": ["running", "planning", "focus"],
            },
        )
        after_edit = client.get("/entries", params={"q": "park", "tag": "running"}).json()
        assert {item["id"] for item in after_edit} == {run_rest["id"], work_only["id"]}


