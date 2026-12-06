"""Opt-in live smoke tests against real local Whisper and llama.cpp services.

Excluded from the routine ``pytest`` command via ``pyproject.toml``
(``addopts = "-m 'not live'"``).

Local prerequisites
-------------------
1. Developer dependencies installed from ``requirements-dev.txt``.
2. A local Whisper model available to ``faster-whisper`` (configured via
   ``WHISPER_MODEL``, default ``base``, and ``WHISPER_DEVICE``, default ``auto``).
3. ``llama-server`` running locally with a loaded GGUF model and reachable at
   ``LLAMA_SERVER_URL`` (default ``http://localhost:8080``), e.g.::

       llama-server -m /path/to/model.gguf --port 8080 --jinja

How to run
----------
Windows PowerShell::

    .\\.venv\\Scripts\\python.exe -m pytest -m live

macOS / Linux::

    .venv/bin/python -m pytest -m live
"""

from __future__ import annotations

from pathlib import Path

import pytest
from fastapi.testclient import TestClient

from backend import llm, main
from backend.config import Settings
from backend.models import Draft, Mood

FIXTURE_AUDIO = Path(__file__).resolve().parent / "fixtures" / "smoke_sample.wav"

FIXED_TRANSCRIPT = (
    "Today was a calm evening after work. I went for a short walk around the "
    "neighborhood and felt grateful for the quiet air. Tomorrow morning I need "
    "to call the dentist and finish reviewing my notes."
)


@pytest.fixture(scope="module")
def live_settings() -> Settings:
    return Settings()


@pytest.fixture(scope="module")
def live_transcriber(live_settings: Settings):
    transcriber = main._load_transcriber(live_settings)
    if transcriber is None:
        pytest.fail(
            f"Live smoke test prerequisite failed: Whisper model "
            f"'{live_settings.whisper_model}' could not be loaded. "
            "Check WHISPER_MODEL, WHISPER_DEVICE, and local model cache."
        )
    return transcriber


def _require_llama_server(settings: Settings) -> None:
    if not llm.check_llama_server(settings.llama_server_url):
        pytest.fail(
            f"Live smoke test prerequisite failed: llama-server is not reachable "
            f"at {settings.llama_server_url}. Start llama-server with a GGUF model "
            "(e.g. `llama-server -m /path/to/model.gguf --port 8080 --jinja`) "
            "before running `pytest -m live`."
        )


def _live_client(
    tmp_path: Path,
    live_settings: Settings,
    live_transcriber=None,
) -> TestClient:
    isolated_settings = live_settings.model_copy(
        update={"journals_dir": str(tmp_path / "journals")}
    )
    app = main.create_app(
        isolated_settings,
        transcriber_loader=lambda _settings: live_transcriber,
    )
    return TestClient(app)


def _transcribe_fixture(client: TestClient, settings: Settings) -> dict:
    assert FIXTURE_AUDIO.is_file(), f"Missing audio fixture: {FIXTURE_AUDIO}"
    response = client.post(
        "/transcribe",
        files={
            "audio": (
                FIXTURE_AUDIO.name,
                FIXTURE_AUDIO.read_bytes(),
                "audio/wav",
            )
        },
    )
    assert response.status_code == 200, response.text
    body = response.json()
    assert isinstance(body["transcript"], str)
    assert body["transcript"].strip(), "Expected a non-empty Transcript from Whisper"
    assert body["audio_duration_seconds"] >= settings.min_recording_seconds
    return body


@pytest.mark.live
def test_live_whisper_transcribes_short_audio_fixture(
    tmp_path: Path, live_settings: Settings, live_transcriber
):
    with _live_client(tmp_path, live_settings, live_transcriber) as client:
        _transcribe_fixture(client, live_settings)


@pytest.mark.live
def test_live_llama_processes_fixed_transcript_into_schema_valid_draft(
    tmp_path: Path, live_settings: Settings
):
    _require_llama_server(live_settings)

    with _live_client(tmp_path, live_settings) as client:
        response = client.post(
            "/process",
            json={
                "transcript": FIXED_TRANSCRIPT,
                "existing_tags": ["work", "health", "evening"],
            },
        )

    assert response.status_code == 200, response.text
    draft = Draft.model_validate(response.json())
    assert draft.title.strip()
    assert draft.summary.strip()
    assert isinstance(draft.mood, Mood)
    assert 3 <= len(draft.tags) <= 5
    assert isinstance(draft.action_items, list)


@pytest.mark.live
def test_live_full_pipeline_audio_fixture_to_saved_entry(
    tmp_path: Path, live_settings: Settings, live_transcriber
):
    _require_llama_server(live_settings)

    with _live_client(tmp_path, live_settings, live_transcriber) as client:
        health = client.get("/health")
        assert health.status_code == 200
        assert health.json()["status"] == "ready"

        transcribed = _transcribe_fixture(client, live_settings)

        process_response = client.post(
            "/process",
            json={"transcript": transcribed["transcript"]},
        )
        assert process_response.status_code == 200, process_response.text
        draft = Draft.model_validate(process_response.json())

        save_response = client.post(
            "/entries",
            json={
                **draft.model_dump(mode="json"),
                "raw_transcript": transcribed["transcript"],
                "audio_duration_seconds": transcribed["audio_duration_seconds"],
            },
        )
        assert save_response.status_code == 201, save_response.text
        saved = save_response.json()

        detail_response = client.get(f"/entries/{saved['id']}")
        assert detail_response.status_code == 200
        detail = detail_response.json()
        assert detail["raw_transcript"] == transcribed["transcript"]
        assert detail["title"] == draft.title
        assert detail["mood"] == draft.mood.value
