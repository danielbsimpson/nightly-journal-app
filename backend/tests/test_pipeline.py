"""Deterministic full-pipeline integration tests.

Exercises the complete core loop through the real FastAPI app, real
``Transcriber`` wrapper, real ``llm`` client, real ``journal`` file storage,
and real ``EntryIndex``:

    record upload -> transcription -> processing -> save -> retrieve

Only the two external runtimes are faked at their boundaries:
- Whisper model + audio decoder (injected into a real ``Transcriber``)
- llama-server HTTP service (injected as an ``httpx.MockTransport``)

No model downloads, network calls, or live services are required.
"""

from __future__ import annotations

import json
import os
import types
from pathlib import Path

import httpx
import numpy as np
from fastapi.testclient import TestClient

from backend import main, stt
from backend.config import Settings


class _FakeSegment:
    def __init__(self, text: str) -> None:
        self.text = text


class _FakeWhisperModel:
    """Stand-in for ``faster_whisper.WhisperModel``."""

    def __init__(self, segments: list[str]) -> None:
        self._segments = [_FakeSegment(text) for text in segments]
        self.calls: list[dict] = []

    def transcribe(self, audio, **kwargs):
        self.calls.append(kwargs)
        info = types.SimpleNamespace(duration=len(audio) / stt.SAMPLE_RATE)
        return iter(self._segments), info


def _fake_llama_transport(draft_payload: dict, *, calls: list[dict]) -> httpx.MockTransport:
    """Stand-in for llama-server handling ``GET /health`` and ``POST /v1/chat/completions``."""

    def handler(request: httpx.Request) -> httpx.Response:
        if request.method == "GET" and request.url.path == "/health":
            return httpx.Response(200, json={"status": "ok"})
        if request.method == "POST" and request.url.path == "/v1/chat/completions":
            body = json.loads(request.content)
            calls.append(body)
            return httpx.Response(
                200,
                json={
                    "choices": [
                        {
                            "message": {
                                "role": "assistant",
                                "content": json.dumps(draft_payload),
                            }
                        }
                    ]
                },
            )
        return httpx.Response(404, json={"error": "not found"})

    return httpx.MockTransport(handler)


def _make_pipeline_app(
    journals_dir: Path,
    *,
    segments: list[str],
    duration_seconds: float,
    llm_transport: httpx.BaseTransport,
    expected_bytes: bytes | None = None,
):
    decoded_paths: list[str] = []

    def fake_decode(audio_path: str, sampling_rate: int = stt.SAMPLE_RATE):
        decoded_paths.append(audio_path)
        if expected_bytes is not None:
            assert Path(audio_path).read_bytes() == expected_bytes
        return np.zeros(int(duration_seconds * sampling_rate), dtype=np.float32)

    whisper_model = _FakeWhisperModel(segments)

    def load_fake_transcriber(settings: Settings) -> stt.Transcriber:
        return stt.Transcriber(
            device="cpu",
            language=settings.whisper_language,
            min_seconds=settings.min_recording_seconds,
            model=whisper_model,
            decode=fake_decode,
        )

    settings = Settings(
        _env_file=None,
        journals_dir=str(journals_dir),
        llama_server_url="http://llama.local:8080",
    )
    app = main.create_app(
        settings,
        transcriber_loader=load_fake_transcriber,
        llm_transport=llm_transport,
    )
    return app, settings, load_fake_transcriber, decoded_paths


def test_full_pipeline_upload_transcribe_process_save_and_retrieve(tmp_path: Path):
    journals_dir = tmp_path / "journals"
    uploaded_bytes = b"RIFF-fake-recording-payload"
    duration_seconds = 6.5

    expected_draft = {
        "title": "Evening Walk After a Long Day",
        "summary": (
            "Work felt long today, but getting outside for an evening walk "
            "helped me reset. I made a note to email Sam tomorrow."
        ),
        "mood": "reflective",
        "tags": ["work", "walking", "evening"],
        "action_items": ["Email Sam tomorrow"],
    }
    llm_calls: list[dict] = []
    llama_transport = _fake_llama_transport(expected_draft, calls=llm_calls)

    app, settings, load_fake_transcriber, decoded_paths = _make_pipeline_app(
        journals_dir,
        segments=[
            " Today was long at work,",
            " but the evening walk cleared my head.",
            " I need to email Sam tomorrow.",
        ],
        duration_seconds=duration_seconds,
        llm_transport=llama_transport,
        expected_bytes=uploaded_bytes,
    )

    with TestClient(app) as client:
        # 1. Readiness reports both stages up via the injected boundaries.
        health = client.get("/health")
        assert health.status_code == 200
        assert health.json() == {
            "status": "ready",
            "transcription": {"ready": True, "device": "cpu"},
            "processing": {"ready": True},
        }

        # 2. Upload a Recording and transcribe it; temporary audio is discarded.
        transcribe_response = client.post(
            "/transcribe",
            files={"audio": ("recording.webm", uploaded_bytes, "audio/webm")},
        )
        assert transcribe_response.status_code == 200
        transcribed = transcribe_response.json()
        expected_transcript = (
            "Today was long at work, but the evening walk cleared my head. "
            "I need to email Sam tomorrow."
        )
        assert transcribed == {
            "transcript": expected_transcript,
            "audio_duration_seconds": duration_seconds,
        }
        assert len(decoded_paths) == 1
        assert not os.path.exists(decoded_paths[0])

        # 3. Process the Transcript into a Draft without touching disk.
        process_response = client.post(
            "/process",
            json={
                "transcript": transcribed["transcript"],
                "existing_tags": ["work", "family"],
            },
        )
        assert process_response.status_code == 200
        draft = process_response.json()
        assert draft == expected_draft
        assert len(llm_calls) == 1
        assert expected_transcript in llm_calls[0]["messages"][1]["content"]
        assert "work, family" in llm_calls[0]["messages"][1]["content"]
        assert list(journals_dir.glob("*.json")) == []

        # 4. Save the reviewed Draft as a persisted Entry.
        save_payload = {
            **draft,
            "raw_transcript": transcribed["transcript"],
            "audio_duration_seconds": transcribed["audio_duration_seconds"],
        }
        save_response = client.post("/entries", json=save_payload)
        assert save_response.status_code == 201
        saved = save_response.json()
        assert saved["id"]
        assert saved["edited_at"] is None
        assert saved["raw_transcript"] == expected_transcript
        assert saved["audio_duration_seconds"] == duration_seconds
        saved_files = list(journals_dir.glob("*.json"))
        assert len(saved_files) == 1

        # 5. Retrieve via both the list index and full Entry detail endpoint.
        list_response = client.get("/entries")
        assert list_response.status_code == 200
        entries = list_response.json()
        assert len(entries) == 1
        assert entries[0]["id"] == saved["id"]
        assert entries[0]["title"] == expected_draft["title"]
        assert entries[0]["mood"] == "reflective"
        assert entries[0]["valence"] == 0
        assert entries[0]["tags"] == ["work", "walking", "evening"]
        assert entries[0]["journal_day"]
        assert "raw_transcript" not in entries[0]

        detail_response = client.get(f"/entries/{saved['id']}")
        assert detail_response.status_code == 200
        detail = detail_response.json()
        assert detail["id"] == saved["id"]
        assert detail["title"] == expected_draft["title"]
        assert detail["summary"] == expected_draft["summary"]
        assert detail["mood"] == "reflective"
        assert detail["valence"] == 0
        assert detail["tags"] == ["work", "walking", "evening"]
        assert detail["action_items"] == ["Email Sam tomorrow"]
        assert detail["raw_transcript"] == expected_transcript
        assert detail["audio_duration_seconds"] == duration_seconds
        assert detail["journal_day"] == entries[0]["journal_day"]

    # 6. A fresh app instance rebuilds the index from disk and retrieves the same Entry.
    restarted_app = main.create_app(
        settings,
        transcriber_loader=load_fake_transcriber,
        llm_transport=llama_transport,
    )
    with TestClient(restarted_app) as restarted_client:
        restarted_list = restarted_client.get("/entries")
        assert restarted_list.status_code == 200
        assert [item["id"] for item in restarted_list.json()] == [saved["id"]]

        restarted_detail = restarted_client.get(f"/entries/{saved['id']}")
        assert restarted_detail.status_code == 200
        assert restarted_detail.json() == detail


def test_pipeline_transcription_succeeds_when_llama_server_is_unavailable(
    tmp_path: Path,
):
    journals_dir = tmp_path / "journals"

    def offline_handler(request: httpx.Request) -> httpx.Response:
        raise httpx.ConnectError("connection refused", request=request)

    app, _settings, _loader, decoded_paths = _make_pipeline_app(
        journals_dir,
        segments=[" A quiet night with no LLM running."],
        duration_seconds=4.0,
        llm_transport=httpx.MockTransport(offline_handler),
    )

    with TestClient(app) as client:
        health = client.get("/health")
        assert health.status_code == 200
        assert health.json() == {
            "status": "degraded",
            "transcription": {"ready": True, "device": "cpu"},
            "processing": {"ready": False},
        }

        transcribe_response = client.post(
            "/transcribe",
            files={"audio": ("recording.webm", b"fake-audio", "audio/webm")},
        )
        assert transcribe_response.status_code == 200
        transcribed = transcribe_response.json()
        assert transcribed["transcript"] == "A quiet night with no LLM running."
        assert not os.path.exists(decoded_paths[0])

        process_response = client.post(
            "/process",
            json={"transcript": transcribed["transcript"]},
        )
        assert process_response.status_code == 503
        assert process_response.json()["error"]["code"] == "LLM_UNAVAILABLE"
        assert process_response.json()["error"]["retryable"] is True
        assert list(journals_dir.glob("*.json")) == []

