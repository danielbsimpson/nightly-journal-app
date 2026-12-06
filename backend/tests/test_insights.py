"""API tests for ``GET /insights`` (Mood trends, frequent Tags, totals, and Streaks)."""

from __future__ import annotations

import json
from datetime import datetime, timezone
from pathlib import Path
from uuid import uuid4

from fastapi.testclient import TestClient

from backend import main
from backend.config import Settings

_UTC = timezone.utc  # noqa: UP017


def _local_dt(year: int, month: int, day: int, hour: int, minute: int = 0) -> datetime:
    """Build an aware datetime in the host's local timezone for that exact date."""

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
    mood: str,
    tags: list[str],
    raw_transcript: str,
    summary: str = "A calm reflection on the day.",
) -> dict:
    journals_dir.mkdir(parents=True, exist_ok=True)
    entry_id = uuid4()
    payload = {
        "id": str(entry_id),
        "created_at": created_at.astimezone(_UTC).isoformat().replace("+00:00", "Z"),
        "edited_at": None,
        "title": title,
        "summary": summary,
        "mood": mood,
        "tags": tags,
        "action_items": [],
        "raw_transcript": raw_transcript,
        "audio_duration_seconds": 30.0,
    }
    filename = f"{created_at:%Y-%m-%d}_entry_{str(entry_id)[:8]}.json"
    (journals_dir / filename).write_text(json.dumps(payload, indent=2), encoding="utf-8")
    return payload


def test_insights_returns_zeroed_aggregates_for_empty_journal(monkeypatch, tmp_path):
    journals_dir = tmp_path / "journal"
    fixed_now = _local_dt(2026, 6, 15, 20, 0)
    monkeypatch.setattr(main, "_current_time", lambda: fixed_now, raising=False)

    with _client(monkeypatch, journals_dir=journals_dir, day_boundary_hour=4) as client:
        response = client.get("/insights")

    assert response.status_code == 200
    assert response.json() == {
        "total_entries": 0,
        "total_words": 0,
        "current_streak": 0,
        "current_journal_day": "2026-06-15",
        "mood_over_time": [],
        "frequent_tags": [],
    }


def test_insights_aggregates_mood_valence_tags_and_word_counts(monkeypatch, tmp_path):
    journals_dir = tmp_path / "journal"
    fixed_now = _local_dt(2026, 6, 15, 22, 0)
    monkeypatch.setattr(main, "_current_time", lambda: fixed_now)

    # Deliberately write out of chronological order to verify sorting.
    entry_day3 = _write_entry(
        journals_dir,
        created_at=_local_dt(2026, 6, 15, 21, 0),
        title="Grateful Evening",
        mood="grateful",
        tags=["family", "rest", "work"],
        raw_transcript="One two three four five.",  # 5 words
    )
    entry_day1 = _write_entry(
        journals_dir,
        created_at=_local_dt(2026, 6, 13, 21, 0),
        title="Anxious Start",
        mood="anxious",
        tags=["work", "focus", "sleep"],
        raw_transcript="Alpha beta gamma.",  # 3 words
    )
    entry_day2 = _write_entry(
        journals_dir,
        created_at=_local_dt(2026, 6, 14, 21, 0),
        title="Quiet Reflection",
        mood="reflective",
        tags=["work", "rest", "walk"],
        raw_transcript="Ten   eleven\ntwelve thirteen.",  # 4 words
    )

    with _client(monkeypatch, journals_dir=journals_dir, day_boundary_hour=4) as client:
        response = client.get("/insights")

    assert response.status_code == 200
    body = response.json()
    assert body["total_entries"] == 3
    assert body["total_words"] == 12
    assert body["current_streak"] == 3
    assert body["current_journal_day"] == "2026-06-15"

    assert [
        (p["entry_id"], p["journal_day"], p["mood"], p["valence"], p["title"])
        for p in body["mood_over_time"]
    ] == [
        (entry_day1["id"], "2026-06-13", "anxious", -1, "Anxious Start"),
        (entry_day2["id"], "2026-06-14", "reflective", 0, "Quiet Reflection"),
        (entry_day3["id"], "2026-06-15", "grateful", 1, "Grateful Evening"),
    ]

    # Frequent tags ordered by count desc, then alphabetically.
    assert body["frequent_tags"] == [
        {"tag": "work", "count": 3},
        {"tag": "rest", "count": 2},
        {"tag": "family", "count": 1},
        {"tag": "focus", "count": 1},
        {"tag": "sleep", "count": 1},
        {"tag": "walk", "count": 1},
    ]


def test_streak_preserves_yesterday_until_current_journal_day_ends(monkeypatch, tmp_path):
    journals_dir = tmp_path / "journal"

    # Entries on June 13 and June 14 (two Entries on June 14 count as one Journal Day).
    _write_entry(
        journals_dir,
        created_at=_local_dt(2026, 6, 13, 21, 0),
        title="Day One",
        mood="neutral",
        tags=["a", "b", "c"],
        raw_transcript="First day words.",
    )
    _write_entry(
        journals_dir,
        created_at=_local_dt(2026, 6, 14, 19, 0),
        title="Day Two Morning",
        mood="hopeful",
        tags=["a", "b", "c"],
        raw_transcript="Second day first entry.",
    )
    _write_entry(
        journals_dir,
        created_at=_local_dt(2026, 6, 14, 23, 0),
        title="Day Two Night",
        mood="excited",
        tags=["a", "b", "c"],
        raw_transcript="Second day second entry.",
    )

    current_time = _local_dt(2026, 6, 15, 9, 0)
    monkeypatch.setattr(main, "_current_time", lambda: current_time)

    with _client(monkeypatch, journals_dir=journals_dir, day_boundary_hour=4) as client:
        # Current Journal Day (June 15) has not ended unwritten yet -> streak stays 2.
        morning = client.get("/insights").json()
        assert morning["current_journal_day"] == "2026-06-15"
        assert morning["current_streak"] == 2

        # Still June 15 Journal Day at 03:30 local time on June 16 (before 04:00 boundary).
        current_time = _local_dt(2026, 6, 16, 3, 30)
        before_boundary = client.get("/insights").json()
        assert before_boundary["current_journal_day"] == "2026-06-15"
        assert before_boundary["current_streak"] == 2

        # Once 04:00 on June 16 passes, June 15 ended unwritten -> streak resets to 0.
        current_time = _local_dt(2026, 6, 16, 4, 0)
        after_boundary = client.get("/insights").json()
        assert after_boundary["current_journal_day"] == "2026-06-16"
        assert after_boundary["current_streak"] == 0


def test_streak_counts_only_consecutive_days_after_a_gap(monkeypatch, tmp_path):
    journals_dir = tmp_path / "journal"
    fixed_now = _local_dt(2026, 6, 15, 22, 0)
    monkeypatch.setattr(main, "_current_time", lambda: fixed_now)

    # Gap on June 14 -> streak is only 1 (June 15).
    _write_entry(
        journals_dir,
        created_at=_local_dt(2026, 6, 13, 21, 0),
        title="Before Gap",
        mood="sad",
        tags=["a", "b", "c"],
        raw_transcript="Before the gap.",
    )
    _write_entry(
        journals_dir,
        created_at=_local_dt(2026, 6, 15, 21, 0),
        title="Today",
        mood="hopeful",
        tags=["a", "b", "c"],
        raw_transcript="Back again today.",
    )

    with _client(monkeypatch, journals_dir=journals_dir, day_boundary_hour=4) as client:
        body = client.get("/insights").json()

    assert body["current_streak"] == 1


def test_insights_journal_day_boundary_matches_entry_browsing(monkeypatch, tmp_path):
    journals_dir = tmp_path / "journal"

    # 01:30 local time on June 15 belongs to June 14 under a 04:00 boundary,
    # and to June 15 under a 00:00 boundary.
    late_night = _write_entry(
        journals_dir,
        created_at=_local_dt(2026, 6, 15, 1, 30),
        title="Late Night Thought",
        mood="reflective",
        tags=["night", "sleep", "ideas"],
        raw_transcript="Still awake past midnight.",
    )
    fixed_now = _local_dt(2026, 6, 15, 2, 0)
    monkeypatch.setattr(main, "_current_time", lambda: fixed_now)

    with _client(monkeypatch, journals_dir=journals_dir, day_boundary_hour=4) as client_4am:
        entries_4am = client_4am.get("/entries").json()
        insights_4am = client_4am.get("/insights").json()

    assert entries_4am[0]["journal_day"] == "2026-06-14"
    assert insights_4am["current_journal_day"] == "2026-06-14"
    assert insights_4am["mood_over_time"][0]["entry_id"] == late_night["id"]
    assert insights_4am["mood_over_time"][0]["journal_day"] == entries_4am[0]["journal_day"]
    assert insights_4am["current_streak"] == 1

    with _client(monkeypatch, journals_dir=journals_dir, day_boundary_hour=0) as client_midnight:
        entries_midnight = client_midnight.get("/entries").json()
        insights_midnight = client_midnight.get("/insights").json()

    assert entries_midnight[0]["journal_day"] == "2026-06-15"
    assert insights_midnight["current_journal_day"] == "2026-06-15"
    assert insights_midnight["mood_over_time"][0]["journal_day"] == entries_midnight[0]["journal_day"]
    assert insights_midnight["current_streak"] == 1


def test_insights_updates_live_on_create_edit_and_delete(monkeypatch, tmp_path):
    journals_dir = tmp_path / "journal"
    local_tz = datetime.now().astimezone().tzinfo
    monkeypatch.setattr(main, "_current_time", lambda: datetime.now(local_tz))

    with _client(monkeypatch, journals_dir=journals_dir, day_boundary_hour=4) as client:
        created = client.post(
            "/entries",
            json={
                "title": "Fresh Entry",
                "summary": "A good start.",
                "mood": "frustrated",
                "tags": ["work", "planning", "focus"],
                "action_items": [],
                "raw_transcript": "One two three four.",
                "audio_duration_seconds": 12.0,
            },
        ).json()

        after_create = client.get("/insights").json()
        assert after_create["total_entries"] == 1
        assert after_create["total_words"] == 4
        assert after_create["current_streak"] == 1
        assert after_create["mood_over_time"][0]["mood"] == "frustrated"
        assert after_create["mood_over_time"][0]["valence"] == -1

        client.patch(
            f"/entries/{created['id']}",
            json={
                "mood": "grateful",
                "tags": ["rest", "family", "walk"],
            },
        )
        after_edit = client.get("/insights").json()
        assert after_edit["total_entries"] == 1
        assert after_edit["total_words"] == 4
        assert after_edit["mood_over_time"][0]["mood"] == "grateful"
        assert after_edit["mood_over_time"][0]["valence"] == 1
        assert [t["tag"] for t in after_edit["frequent_tags"]] == ["family", "rest", "walk"]

        client.delete(f"/entries/{created['id']}")
        after_delete = client.get("/insights").json()
        assert after_delete["total_entries"] == 0
        assert after_delete["total_words"] == 0
        assert after_delete["current_streak"] == 0
        assert after_delete["mood_over_time"] == []
        assert after_delete["frequent_tags"] == []
