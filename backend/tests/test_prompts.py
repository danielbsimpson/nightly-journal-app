"""Tests for optional Prompts: model, persistence, processing, API, and exports."""

from __future__ import annotations

import json
from datetime import datetime, timezone
from uuid import uuid4

import pytest
from pydantic import ValidationError

from backend.journal import load_entry, save_entry, update_entry
from backend.models import Entry, EntryCreate, EntryDetail, EntryUpdate

_UTC = timezone.utc  # noqa: UP017

BASE_ENTRY_PAYLOAD = {
    "title": "A Calm Evening",
    "summary": "Unwound after a long week with a quiet walk.",
    "mood": "reflective",
    "tags": ["evening", "walking", "rest"],
    "action_items": ["Read before bed"],
    "raw_transcript": "I took a slow walk after dinner and felt my shoulders drop.",
    "audio_duration_seconds": 18.5,
}


def test_entry_create_accepts_optional_prompt_and_strips_whitespace():
    entry_create = EntryCreate.model_validate(
        {
            **BASE_ENTRY_PAYLOAD,
            "prompt": "  What lingered with you most from today?  ",
        }
    )

    assert entry_create.prompt == "What lingered with you most from today?"
    assert entry_create.raw_transcript == BASE_ENTRY_PAYLOAD["raw_transcript"]


def test_entry_create_defaults_prompt_to_none_when_omitted():
    entry_create = EntryCreate.model_validate(BASE_ENTRY_PAYLOAD)

    assert entry_create.prompt is None


def test_entry_create_rejects_blank_prompt():
    with pytest.raises(ValidationError):
        EntryCreate.model_validate({**BASE_ENTRY_PAYLOAD, "prompt": "   "})


def test_entry_persists_prompt_separately_from_transcript(tmp_path):
    prompt_text = "What are you grateful for tonight?"
    entry = Entry(**BASE_ENTRY_PAYLOAD, prompt=prompt_text)

    saved = save_entry(entry, tmp_path)
    loaded = load_entry(saved.id, tmp_path)

    assert loaded is not None
    assert loaded.prompt == prompt_text
    assert loaded.raw_transcript == BASE_ENTRY_PAYLOAD["raw_transcript"]
    assert prompt_text not in loaded.raw_transcript


def test_legacy_entry_json_without_prompt_field_loads_with_none(tmp_path):
    entry_id = uuid4()
    legacy_payload = {
        "id": str(entry_id),
        "created_at": datetime(2026, 11, 10, 22, 0, tzinfo=_UTC).isoformat().replace("+00:00", "Z"),
        "edited_at": None,
        **BASE_ENTRY_PAYLOAD,
    }
    assert "prompt" not in legacy_payload
    filename = f"2026-11-10_a-calm-evening_{str(entry_id)[:8]}.json"
    (tmp_path / filename).write_text(json.dumps(legacy_payload, indent=2), encoding="utf-8")

    loaded = load_entry(entry_id, tmp_path)

    assert loaded is not None
    assert loaded.prompt is None
    assert loaded.raw_transcript == BASE_ENTRY_PAYLOAD["raw_transcript"]


def test_entry_update_rejects_prompt_and_preserves_existing_prompt(tmp_path):
    prompt_text = "What small moment stood out today?"
    entry = Entry(**BASE_ENTRY_PAYLOAD, prompt=prompt_text)
    saved = save_entry(entry, tmp_path)

    with pytest.raises(ValidationError):
        EntryUpdate.model_validate({"prompt": "Different prompt"})

    updated = update_entry(
        saved.id,
        EntryUpdate(title="Updated Calm Evening"),
        tmp_path,
    )

    assert updated is not None
    assert updated.title == "Updated Calm Evening"
    assert updated.prompt == prompt_text


def test_entry_detail_exposes_prompt():
    entry = Entry(**BASE_ENTRY_PAYLOAD, prompt="What helped you feel grounded today?")
    detail = EntryDetail(**entry.model_dump(), journal_day=datetime(2026, 11, 10).date())

    assert detail.prompt == "What helped you feel grounded today?"


def test_exports_include_prompt_when_present_and_omit_when_absent():
    from backend.export import render_entry_markdown, render_entry_text

    prompt_text = "What lingered with you most from today?"
    with_prompt = Entry(**BASE_ENTRY_PAYLOAD, prompt=prompt_text)
    without_prompt = Entry(**BASE_ENTRY_PAYLOAD)

    md_with = render_entry_markdown(with_prompt)
    md_without = render_entry_markdown(without_prompt)
    txt_with = render_entry_text(with_prompt)
    txt_without = render_entry_text(without_prompt)

    assert f"## Prompt\n\n{prompt_text}" in md_with
    assert "## Prompt" not in md_without
    assert f"Prompt\n{prompt_text}" in txt_with
    assert "\nPrompt\n" not in txt_without


def test_process_transcript_includes_prompt_as_context_separate_from_transcript():
    import httpx

    from backend import llm
    from backend.config import Settings

    captured: dict = {}
    draft_json = {
        "title": "Evening Walk Clarity",
        "summary": "A slow walk after dinner helped me unwind.",
        "mood": "reflective",
        "tags": ["evening", "walking", "rest"],
        "action_items": [],
    }

    def handler(request):
        captured.update(json.loads(request.content))
        return httpx.Response(
            200,
            json={"choices": [{"message": {"role": "assistant", "content": json.dumps(draft_json)}}]},
        )

    prompt_text = "What helped you feel grounded today?"
    transcript = "I took a slow walk after dinner and felt my shoulders drop."
    draft = llm.process_transcript(
        transcript,
        Settings(_env_file=None),
        prompt=prompt_text,
        transport=httpx.MockTransport(handler),
    )

    assert draft.title == "Evening Walk Clarity"
    user_message = next(m for m in captured["messages"] if m["role"] == "user")["content"]
    assert prompt_text in user_message
    assert f'Transcript: "{transcript}"' in user_message
    assert prompt_text not in f'Transcript: "{transcript}"'


def test_process_transcript_omits_prompt_section_when_prompt_is_none():
    import httpx

    from backend import llm
    from backend.config import Settings

    captured: dict = {}
    draft_json = {
        "title": "Evening Walk Clarity",
        "summary": "A slow walk after dinner helped me unwind.",
        "mood": "reflective",
        "tags": ["evening", "walking", "rest"],
        "action_items": [],
    }

    def handler(request):
        captured.update(json.loads(request.content))
        return httpx.Response(
            200,
            json={"choices": [{"message": {"role": "assistant", "content": json.dumps(draft_json)}}]},
        )

    transcript = "I took a slow walk after dinner and felt my shoulders drop."
    llm.process_transcript(
        transcript,
        Settings(_env_file=None),
        prompt=None,
        transport=httpx.MockTransport(handler),
    )

    user_message = next(m for m in captured["messages"] if m["role"] == "user")["content"]
    assert user_message == f'Transcript: "{transcript}"'


def _api_client(monkeypatch, tmp_path, *, draft=None):
    from fastapi.testclient import TestClient

    from backend import main
    from backend.config import Settings
    from backend.models import Draft

    calls: list[dict] = []
    effective_draft = draft or Draft(
        title="Evening Walk Clarity",
        summary="A slow walk after dinner helped me unwind.",
        mood="reflective",
        tags=["evening", "walking", "rest"],
        action_items=[],
    )

    def fake_process_transcript(transcript, settings, *, existing_tags=(), prompt=None, **kwargs):
        calls.append(
            {
                "transcript": transcript,
                "existing_tags": list(existing_tags),
                "prompt": prompt,
            }
        )
        return effective_draft

    monkeypatch.setattr(main, "process_transcript", fake_process_transcript)
    monkeypatch.setattr(main, "check_llama_server", lambda *args, **kwargs: True)
    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    app = main.create_app(Settings(journals_dir=str(tmp_path / "journal")))
    return TestClient(app), calls, tmp_path / "journal"


def test_get_prompts_returns_curated_list_of_optional_prompts(monkeypatch, tmp_path):
    client, _, _ = _api_client(monkeypatch, tmp_path)

    with client:
        response = client.get("/prompts")

    assert response.status_code == 200
    prompts = response.json()
    assert isinstance(prompts, list)
    assert len(prompts) >= 5
    assert all(isinstance(item, str) and item.strip() for item in prompts)


def test_process_endpoint_forwards_optional_prompt_and_rejects_blank(monkeypatch, tmp_path):
    client, calls, _ = _api_client(monkeypatch, tmp_path)
    prompt_text = "What lingered with you most from today?"

    with client:
        ok_resp = client.post(
            "/process",
            json={"transcript": "Today was steady.", "prompt": f"  {prompt_text}  "},
        )
        no_prompt_resp = client.post("/process", json={"transcript": "No prompt here."})
        blank_resp = client.post(
            "/process",
            json={"transcript": "Blank prompt.", "prompt": "   "},
        )

    assert ok_resp.status_code == 200
    assert calls[0]["prompt"] == prompt_text
    assert calls[0]["transcript"] == "Today was steady."
    assert no_prompt_resp.status_code == 200
    assert calls[1]["prompt"] is None
    assert blank_resp.status_code == 422


def test_entries_api_persists_prompt_separately_and_supports_legacy_entries(monkeypatch, tmp_path):
    client, calls, journals_dir = _api_client(monkeypatch, tmp_path)
    prompt_text = "What are you grateful for tonight?"

    # Pre-seed a legacy Entry JSON file without a `prompt` field.
    legacy_id = uuid4()
    journals_dir.mkdir(parents=True, exist_ok=True)
    legacy_payload = {
        "id": str(legacy_id),
        "created_at": datetime(2026, 11, 9, 22, 0, tzinfo=_UTC).isoformat().replace("+00:00", "Z"),
        "edited_at": None,
        **BASE_ENTRY_PAYLOAD,
    }
    (journals_dir / f"2026-11-09_legacy_{str(legacy_id)[:8]}.json").write_text(
        json.dumps(legacy_payload, indent=2),
        encoding="utf-8",
    )

    with client:
        created_with = client.post(
            "/entries",
            json={**BASE_ENTRY_PAYLOAD, "prompt": prompt_text},
        )
        created_without = client.post("/entries", json=BASE_ENTRY_PAYLOAD)
        assert created_with.status_code == 201
        assert created_without.status_code == 201

        entry_with_id = created_with.json()["id"]
        entry_without_id = created_without.json()["id"]

        detail_with = client.get(f"/entries/{entry_with_id}")
        detail_without = client.get(f"/entries/{entry_without_id}")
        detail_legacy = client.get(f"/entries/{legacy_id}")

        # PATCH cannot mutate prompt and preserves it on edits.
        bad_patch = client.patch(f"/entries/{entry_with_id}", json={"prompt": "Changed"})
        good_patch = client.patch(f"/entries/{entry_with_id}", json={"title": "Revised Title"})

        # Reprocess carries the saved Prompt back into LLM processing.
        reprocess_resp = client.post(f"/entries/{entry_with_id}/reprocess")

    assert detail_with.status_code == 200
    assert detail_with.json()["prompt"] == prompt_text
    assert detail_with.json()["raw_transcript"] == BASE_ENTRY_PAYLOAD["raw_transcript"]
    assert prompt_text not in detail_with.json()["raw_transcript"]

    assert detail_without.status_code == 200
    assert detail_without.json()["prompt"] is None

    assert detail_legacy.status_code == 200
    assert detail_legacy.json()["prompt"] is None

    assert bad_patch.status_code == 422
    assert good_patch.status_code == 200
    assert good_patch.json()["prompt"] == prompt_text

    assert reprocess_resp.status_code == 200
    assert calls[-1]["prompt"] == prompt_text



