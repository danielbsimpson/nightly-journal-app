"""API tests for exporting saved Entries as JSON, Markdown, and ZIP."""

from __future__ import annotations

import io
import json
import zipfile
from datetime import datetime, timezone
from pathlib import Path
from uuid import uuid4

from fastapi.testclient import TestClient

from backend import main
from backend.config import Settings
from backend.models import Draft

_UTC = timezone.utc  # noqa: UP017


def _local_dt(year: int, month: int, day: int, hour: int, minute: int = 0) -> datetime:
    return datetime(year, month, day, hour, minute).astimezone()


def _client(monkeypatch, *, journals_dir: Path, day_boundary_hour: int = 4) -> TestClient:
    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    monkeypatch.setattr(main, "check_llama_server", lambda *args, **kwargs: True)
    settings = Settings(
        journals_dir=str(journals_dir),
        day_boundary_hour=day_boundary_hour,
    )
    app = main.create_app(settings)
    return TestClient(app)


def _write_entry(
    journals_dir: Path,
    *,
    created_at: datetime,
    title: str,
    summary: str,
    mood: str,
    tags: list[str],
    raw_transcript: str,
    action_items: list[str] | None = None,
    edited_at: datetime | None = None,
    audio_duration_seconds: float = 42.5,
) -> dict:
    journals_dir.mkdir(parents=True, exist_ok=True)
    entry_id = uuid4()
    payload = {
        "id": str(entry_id),
        "created_at": created_at.astimezone(_UTC).isoformat().replace("+00:00", "Z"),
        "edited_at": (
            edited_at.astimezone(_UTC).isoformat().replace("+00:00", "Z")
            if edited_at is not None
            else None
        ),
        "title": title,
        "summary": summary,
        "mood": mood,
        "tags": tags,
        "action_items": action_items or [],
        "raw_transcript": raw_transcript,
        "audio_duration_seconds": audio_duration_seconds,
    }
    filename = f"{created_at:%Y-%m-%d}_entry_{str(entry_id)[:8]}.json"
    (journals_dir / filename).write_text(json.dumps(payload, indent=2), encoding="utf-8")
    return payload


def test_export_json_downloads_all_saved_entries_in_portable_format(monkeypatch, tmp_path):
    journals_dir = tmp_path / "journal"
    later = _write_entry(
        journals_dir,
        created_at=_local_dt(2026, 6, 15, 21, 30),
        title="Evening Walk",
        summary="A quiet walk cleared my head after dinner.",
        mood="grateful",
        tags=["walk", "rest", "evening"],
        action_items=["Stretch before bed"],
        raw_transcript="Went for a quiet walk after dinner and felt grateful.",
        audio_duration_seconds=35.0,
    )
    earlier = _write_entry(
        journals_dir,
        created_at=_local_dt(2026, 6, 15, 1, 15),
        title="Late Night Reflection",
        summary="Wrapped up the project and reflected on the week.",
        mood="reflective",
        tags=["work", "focus", "night"],
        action_items=[],
        raw_transcript="Just finished up past midnight and feeling reflective.",
        audio_duration_seconds=51.2,
    )

    with _client(monkeypatch, journals_dir=journals_dir, day_boundary_hour=4) as client:
        response = client.get("/export?format=json")

    assert response.status_code == 200
    assert response.headers["content-type"].startswith("application/json")
    assert 'attachment; filename="voice-journal-export.json"' in response.headers["content-disposition"]

    payload = response.json()
    assert payload["schema_version"] == 1
    assert isinstance(payload["exported_at"], str)
    assert payload["entry_count"] == 2
    assert [entry["id"] for entry in payload["entries"]] == [earlier["id"], later["id"]]

    first = payload["entries"][0]
    assert first["journal_day"] == "2026-06-14"
    assert first["title"] == "Late Night Reflection"
    assert first["summary"] == "Wrapped up the project and reflected on the week."
    assert first["mood"] == "reflective"
    assert first["valence"] == 0
    assert first["tags"] == ["work", "focus", "night"]
    assert first["action_items"] == []
    assert first["raw_transcript"] == "Just finished up past midnight and feeling reflective."
    assert first["audio_duration_seconds"] == 51.2

    second = payload["entries"][1]
    assert second["journal_day"] == "2026-06-15"
    assert second["valence"] == 1
    assert second["action_items"] == ["Stretch before bed"]


def test_export_markdown_renders_saved_entries_as_readable_markdown(monkeypatch, tmp_path):
    journals_dir = tmp_path / "journal"
    _write_entry(
        journals_dir,
        created_at=_local_dt(2026, 6, 14, 21, 0),
        title="Steady Progress",
        summary="Finished the design notes and felt calm.",
        mood="hopeful",
        tags=["work", "design", "focus"],
        action_items=["Share notes with team", "Book dentist"],
        raw_transcript="I finished the design notes today and felt hopeful.",
    )
    _write_entry(
        journals_dir,
        created_at=_local_dt(2026, 6, 15, 22, 0),
        title="Quiet Night",
        summary="Read a chapter before turning in.",
        mood="neutral",
        tags=["reading", "rest", "evening"],
        action_items=[],
        raw_transcript="Just read a chapter before bed.",
    )

    with _client(monkeypatch, journals_dir=journals_dir, day_boundary_hour=4) as client:
        response = client.get("/export?format=markdown")

    assert response.status_code == 200
    assert response.headers["content-type"].startswith("text/markdown")
    assert 'attachment; filename="voice-journal-export.md"' in response.headers["content-disposition"]

    text = response.text
    assert "# Steady Progress" in text
    assert "2026-06-14" in text
    assert "hopeful" in text
    assert "work, design, focus" in text
    assert "## Summary\n\nFinished the design notes and felt calm." in text
    assert "## Action Items\n\n- Share notes with team\n- Book dentist" in text
    assert "## Transcript\n\nI finished the design notes today and felt hopeful." in text

    assert "# Quiet Night" in text
    assert "Read a chapter before turning in." in text
    assert "Just read a chapter before bed." in text
    # Chronological order: Steady Progress appears before Quiet Night, separated cleanly without mid-document frontmatter.
    assert text.index("# Steady Progress") < text.index("# Quiet Night")
    assert "\n\n---\n\n# Quiet Night" in text
    assert "audio_duration_seconds:" not in text


def test_export_single_entry_markdown_and_missing_entry_returns_404(monkeypatch, tmp_path):
    journals_dir = tmp_path / "journal"
    entry = _write_entry(
        journals_dir,
        created_at=_local_dt(2026, 6, 15, 1, 30),
        title="Midnight Thoughts!",
        summary="Quiet reflection after a long evening.",
        mood="reflective",
        tags=["night", "reflection", "rest"],
        action_items=["Sleep in tomorrow"],
        raw_transcript="Still awake at one thirty reflecting on things.",
    )

    with _client(monkeypatch, journals_dir=journals_dir, day_boundary_hour=4) as client:
        response = client.get(f"/entries/{entry['id']}/export?format=markdown")
        missing = client.get(f"/entries/{uuid4()}/export?format=markdown")

    assert response.status_code == 200
    assert response.headers["content-type"].startswith("text/markdown")
    expected_filename = f"2026-06-14_midnight-thoughts_{entry['id'][:8]}.md"
    assert f'attachment; filename="{expected_filename}"' in response.headers["content-disposition"]

    text = response.text
    assert text.startswith("---\n")
    assert f"id: {entry['id']}" in text
    assert "journal_day: 2026-06-14" in text
    assert "# Midnight Thoughts!" in text
    assert "## Summary\n\nQuiet reflection after a long evening." in text
    assert "## Action Items\n\n- Sleep in tomorrow" in text
    assert "## Transcript\n\nStill awake at one thirty reflecting on things." in text

    assert missing.status_code == 404


def test_export_zip_bundles_multiple_markdown_entries(monkeypatch, tmp_path):
    journals_dir = tmp_path / "journal"
    first = _write_entry(
        journals_dir,
        created_at=_local_dt(2026, 6, 14, 21, 0),
        title="Same Title",
        summary="First entry summary.",
        mood="grateful",
        tags=["one", "two", "three"],
        action_items=["First task"],
        raw_transcript="First entry transcript.",
    )
    second = _write_entry(
        journals_dir,
        created_at=_local_dt(2026, 6, 14, 23, 0),
        title="Same Title",
        summary="Second entry summary.",
        mood="excited",
        tags=["four", "five", "six"],
        action_items=[],
        raw_transcript="Second entry transcript.",
    )

    with _client(monkeypatch, journals_dir=journals_dir, day_boundary_hour=4) as client:
        response = client.get("/export?format=zip")

    assert response.status_code == 200
    assert response.headers["content-type"] == "application/zip"
    assert 'attachment; filename="voice-journal-export.zip"' in response.headers["content-disposition"]

    with zipfile.ZipFile(io.BytesIO(response.content), "r") as archive:
        names = archive.namelist()
        expected_first = f"2026-06-14_same-title_{first['id'][:8]}.md"
        expected_second = f"2026-06-14_same-title_{second['id'][:8]}.md"
        assert names == [expected_first, expected_second]

        first_md = archive.read(expected_first).decode("utf-8")
        second_md = archive.read(expected_second).decode("utf-8")

    assert "# Same Title" in first_md
    assert "First entry summary." in first_md
    assert "- First task" in first_md
    assert "First entry transcript." in first_md

    assert "# Same Title" in second_md
    assert "Second entry summary." in second_md
    assert "## Action Items" not in second_md
    assert "Second entry transcript." in second_md


def test_exports_exclude_unsaved_drafts_and_trashed_entries(monkeypatch, tmp_path):
    journals_dir = tmp_path / "journal"
    kept = _write_entry(
        journals_dir,
        created_at=_local_dt(2026, 6, 15, 21, 0),
        title="Kept Entry",
        summary="This entry stays saved.",
        mood="grateful",
        tags=["keep", "journal", "evening"],
        raw_transcript="Kept transcript words.",
    )
    to_delete = _write_entry(
        journals_dir,
        created_at=_local_dt(2026, 6, 15, 22, 0),
        title="Trashed Entry",
        summary="This entry will be deleted.",
        mood="sad",
        tags=["trash", "remove", "old"],
        raw_transcript="Trashed transcript words.",
    )

    # Also pre-populate a file directly inside .trash to ensure disk scan ignores it.
    _write_entry(
        journals_dir / ".trash",
        created_at=_local_dt(2026, 6, 13, 21, 0),
        title="Preexisting Trash",
        summary="Already in trash.",
        mood="anxious",
        tags=["trash", "old", "hidden"],
        raw_transcript="Preexisting trash transcript.",
    )

    monkeypatch.setattr(
        main,
        "process_transcript",
        lambda transcript, settings, existing_tags=None: Draft(
            title="Unsaved Draft Title",
            summary="Draft summary that is never saved.",
            mood="hopeful",
            tags=["draft", "unsaved", "temp"],
            action_items=["Never exported"],
        ),
    )

    with _client(monkeypatch, journals_dir=journals_dir, day_boundary_hour=4) as client:
        # Produce a Draft via /process without saving it via POST /entries.
        draft_resp = client.post("/process", json={"transcript": "Draft transcript words."})
        assert draft_resp.status_code == 200

        # Delete the second Entry so it moves to journals/.trash/.
        delete_resp = client.delete(f"/entries/{to_delete['id']}")
        assert delete_resp.status_code == 200

        json_resp = client.get("/export?format=json")
        md_resp = client.get("/export?format=markdown")
        zip_resp = client.get("/export?format=zip")
        trashed_single = client.get(f"/entries/{to_delete['id']}/export?format=markdown")

    assert json_resp.status_code == 200
    json_payload = json_resp.json()
    assert json_payload["entry_count"] == 1
    assert [entry["id"] for entry in json_payload["entries"]] == [kept["id"]]

    assert md_resp.status_code == 200
    assert "Kept Entry" in md_resp.text
    assert "Trashed Entry" not in md_resp.text
    assert "Preexisting Trash" not in md_resp.text
    assert "Unsaved Draft Title" not in md_resp.text

    assert zip_resp.status_code == 200
    with zipfile.ZipFile(io.BytesIO(zip_resp.content), "r") as archive:
        assert archive.namelist() == [f"2026-06-15_kept-entry_{kept['id'][:8]}.md"]

    assert trashed_single.status_code == 404


def test_export_empty_journal_and_invalid_format(monkeypatch, tmp_path):
    journals_dir = tmp_path / "journal"

    with _client(monkeypatch, journals_dir=journals_dir, day_boundary_hour=4) as client:
        json_resp = client.get("/export")
        md_resp = client.get("/export?format=markdown")
        zip_resp = client.get("/export?format=zip")
        bad_resp = client.get("/export?format=pdf")

    assert json_resp.status_code == 200
    assert json_resp.json()["entry_count"] == 0
    assert json_resp.json()["entries"] == []

    assert md_resp.status_code == 200
    assert "No saved Entries." in md_resp.text

    assert zip_resp.status_code == 200
    assert zip_resp.headers["content-type"] == "application/zip"
    with zipfile.ZipFile(io.BytesIO(zip_resp.content), "r") as archive:
        assert archive.namelist() == []

    assert bad_resp.status_code == 422


def test_export_single_entry_json_and_markdown_frontmatter_details(monkeypatch, tmp_path):
    journals_dir = tmp_path / "journal"
    edited_time = _local_dt(2026, 6, 16, 8, 30)
    entry = _write_entry(
        journals_dir,
        created_at=_local_dt(2026, 6, 15, 21, 0),
        edited_at=edited_time,
        title="Edited Note",
        summary="Refined summary after edit.",
        mood="grateful",
        tags=["mental health", "rest", "focus: deep"],
        action_items=[],
        raw_transcript="Original verbatim words.",
    )

    with _client(monkeypatch, journals_dir=journals_dir, day_boundary_hour=4) as client:
        json_resp = client.get(f"/entries/{entry['id']}/export?format=json")
        md_resp = client.get(f"/entries/{entry['id']}/export?format=markdown")

    assert json_resp.status_code == 200
    assert json_resp.headers["content-type"].startswith("application/json")
    expected_json_name = f"2026-06-15_edited-note_{entry['id'][:8]}.json"
    assert f'attachment; filename="{expected_json_name}"' in json_resp.headers["content-disposition"]
    payload = json_resp.json()
    assert payload["schema_version"] == 1
    assert payload["entry_count"] == 1
    assert payload["entries"][0]["id"] == entry["id"]
    assert payload["entries"][0]["edited_at"] == entry["edited_at"]

    assert md_resp.status_code == 200
    assert f"edited_at: {entry['edited_at']}" in md_resp.text
    assert '  - "mental health"' in md_resp.text
    assert "  - rest" in md_resp.text
    assert '  - "focus: deep"' in md_resp.text
    assert "## Action Items" not in md_resp.text


