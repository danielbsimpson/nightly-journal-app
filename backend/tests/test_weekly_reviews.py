"""Tests for opt-in Weekly Reviews spanning Monday–Sunday Journal Days."""

from __future__ import annotations

import json
from datetime import date, datetime, timezone
from uuid import uuid4

import httpx
import pytest
from pydantic import ValidationError

from backend.config import Settings
from backend.llm import ProcessingFailedError, generate_weekly_review
from backend.models import Entry, WeeklyReview, WeeklyReviewDraft

_UTC = timezone.utc  # noqa: UP017


def _sample_entry(
    *,
    created_at: datetime | None = None,
    title: str = "Quiet Tuesday",
    summary: str = "A steady workday followed by a long evening walk.",
    mood: str = "reflective",
    tags: list[str] | None = None,
    action_items: list[str] | None = None,
    raw_transcript: str = "Today felt steady and I took a long walk after work.",
) -> Entry:
    return Entry(
        id=uuid4(),
        created_at=created_at or datetime(2026, 6, 9, 22, 0, tzinfo=_UTC),
        title=title,
        summary=summary,
        mood=mood,
        tags=tags or ["work", "walk", "evening"],
        action_items=action_items or [],
        raw_transcript=raw_transcript,
        audio_duration_seconds=25.0,
    )


def test_weekly_review_draft_validates_and_normalizes_fields():
    draft = WeeklyReviewDraft(
        title="  Finding a calmer pace  ",
        overview="Across the week, evening walks helped decompress after busy workdays.",
        themes=["  Work boundaries ", "evening walks"],
        highlights=["Finished the release checklist on Thursday."],
        open_threads=["Decide whether to block Friday afternoons."],
    )

    assert draft.title == "Finding a calmer pace"
    assert draft.themes == ["Work boundaries", "evening walks"]
    assert draft.highlights == ["Finished the release checklist on Thursday."]
    assert draft.open_threads == ["Decide whether to block Friday afternoons."]


def test_weekly_review_rejects_non_monday_week_start_or_mismatched_end():
    with pytest.raises(ValidationError):
        WeeklyReview(
            week_start=date(2026, 6, 9),  # Tuesday
            week_end=date(2026, 6, 15),
            generated_at=datetime(2026, 6, 16, 12, 0, tzinfo=_UTC),
            title="Invalid week",
            overview="Should fail because week_start is not Monday.",
            themes=["boundaries"],
            source_entry_ids=[uuid4()],
            source_entry_count=1,
            source_fingerprint="abc123",
        )

    with pytest.raises(ValidationError):
        WeeklyReview(
            week_start=date(2026, 6, 8),  # Monday
            week_end=date(2026, 6, 13),  # Saturday instead of Sunday
            generated_at=datetime(2026, 6, 16, 12, 0, tzinfo=_UTC),
            title="Invalid week end",
            overview="Should fail because week_end is not Sunday.",
            themes=["boundaries"],
            source_entry_ids=[uuid4()],
            source_entry_count=1,
            source_fingerprint="abc123",
        )


def test_weekly_review_is_always_labelled_as_model_interpretation():
    review = WeeklyReview(
        week_start=date(2026, 6, 8),
        week_end=date(2026, 6, 14),
        generated_at=datetime(2026, 6, 15, 12, 0, tzinfo=_UTC),
        title="Steady momentum",
        overview="You returned to quiet walks several evenings this week.",
        themes=["routine", "rest"],
        source_entry_ids=[uuid4()],
        source_entry_count=1,
        source_fingerprint="deadbeef",
    )

    assert review.is_model_interpretation is True
    assert "model interpretation" in review.interpretation_label.lower()


def test_generate_weekly_review_calls_llama_server_with_json_schema_and_repairs_once():
    calls = 0

    def handler(request: httpx.Request) -> httpx.Response:
        nonlocal calls
        calls += 1
        body = json.loads(request.content.decode("utf-8"))
        assert body["response_format"]["type"] == "json_schema"
        assert body["response_format"]["json_schema"]["name"] == "weekly_review"

        if calls == 1:
            # Invalid: themes is empty (requires at least 1 theme).
            bad_content = json.dumps(
                {
                    "title": "A quiet week",
                    "overview": "Several calm evenings.",
                    "themes": [],
                    "highlights": [],
                    "open_threads": [],
                }
            )
            return httpx.Response(
                200,
                json={"choices": [{"message": {"content": bad_content}}]},
            )

        good_content = json.dumps(
            {
                "title": "A quiet week",
                "overview": "Several calm evenings helped reset after work.",
                "themes": ["rest", "evening walks"],
                "highlights": ["Wrapped up the migration cleanly."],
                "open_threads": ["Plan a weekend hike."],
            }
        )
        return httpx.Response(
            200,
            json={"choices": [{"message": {"content": good_content}}]},
        )

    transport = httpx.MockTransport(handler)
    settings = Settings()
    entry = _sample_entry()

    draft = generate_weekly_review(
        date(2026, 6, 8),
        date(2026, 6, 14),
        [(date(2026, 6, 9), entry)],
        settings,
        transport=transport,
    )

    assert calls == 2
    assert draft.title == "A quiet week"
    assert draft.themes == ["rest", "evening walks"]


def test_generate_weekly_review_raises_processing_failed_when_repair_also_invalid():
    def handler(_request: httpx.Request) -> httpx.Response:
        return httpx.Response(
            200,
            json={"choices": [{"message": {"content": "{not json"}}]},
        )

    transport = httpx.MockTransport(handler)
    settings = Settings()
    entry = _sample_entry()

    with pytest.raises(ProcessingFailedError):
        generate_weekly_review(
            date(2026, 6, 8),
            date(2026, 6, 14),
            [(date(2026, 6, 9), entry)],
            settings,
            transport=transport,
        )


def _local_dt(year: int, month: int, day: int, hour: int, minute: int = 0) -> datetime:
    return datetime(year, month, day, hour, minute).astimezone()


def _fake_draft(week_start: date, week_end: date, entries) -> WeeklyReviewDraft:
    return WeeklyReviewDraft(
        title=f"Week of {week_start.isoformat()}",
        overview=f"Synthesized {len(entries)} entry/entries from {week_start} to {week_end}.",
        themes=["reflection", "pace"],
        highlights=[entries[0][1].title],
        open_threads=["Keep noticing evening energy."],
    )


def test_monday_sunday_journal_day_boundaries_respect_day_boundary_hour():
    from backend.weekly_reviews import (
        group_entries_by_week,
        is_week_completed,
        week_end_for,
        week_start_for,
    )

    # 2026-06-08 is Monday, 2026-06-14 is Sunday, 2026-06-15 is next Monday.
    assert week_start_for(date(2026, 6, 8)) == date(2026, 6, 8)
    assert week_start_for(date(2026, 6, 14)) == date(2026, 6, 8)
    assert week_end_for(date(2026, 6, 8)) == date(2026, 6, 14)

    # At 03:30 on Monday 2026-06-15 (before DAY_BOUNDARY_HOUR=4), the Journal Day
    # is still Sunday 2026-06-14, so the 2026-06-08..2026-06-14 week has NOT ended.
    assert not is_week_completed(
        date(2026, 6, 8),
        now=_local_dt(2026, 6, 15, 3, 30),
        day_boundary_hour=4,
    )
    # At 04:00 on Monday 2026-06-15, the Journal Day rolls over to Monday 2026-06-15.
    assert is_week_completed(
        date(2026, 6, 8),
        now=_local_dt(2026, 6, 15, 4, 0),
        day_boundary_hour=4,
    )

    # Entry at 03:30 on Monday 2026-06-08 belongs to Sunday 2026-06-07 (previous week).
    prev_week_late_night = _sample_entry(
        created_at=_local_dt(2026, 6, 8, 3, 30),
        title="Late Sunday night",
    )
    # Entry at 03:30 on Monday 2026-06-15 belongs to Sunday 2026-06-14 (current week).
    this_week_late_night = _sample_entry(
        created_at=_local_dt(2026, 6, 15, 3, 30),
        title="Late next Sunday night",
    )
    grouped = group_entries_by_week(
        [prev_week_late_night, this_week_late_night],
        day_boundary_hour=4,
    )
    assert list(grouped.keys()) == [date(2026, 6, 1), date(2026, 6, 8)]
    assert grouped[date(2026, 6, 1)][0][0] == date(2026, 6, 7)
    assert grouped[date(2026, 6, 8)][0][0] == date(2026, 6, 14)


def test_sync_is_noop_when_weekly_reviews_disabled(tmp_path):
    from backend.weekly_reviews import is_enabled, sync_completed_weeks

    journals_dir = tmp_path / "journals"
    settings = Settings(journals_dir=str(journals_dir), day_boundary_hour=4)
    entry = _sample_entry(created_at=_local_dt(2026, 6, 10, 21, 0))
    calls: list[date] = []

    def generator(week_start, week_end, entries, _settings, **_kwargs):
        calls.append(week_start)
        return _fake_draft(week_start, week_end, entries)

    assert is_enabled(journals_dir, default_enabled=settings.weekly_reviews_enabled) is False
    result = sync_completed_weeks(
        journals_dir,
        entries=[entry],
        settings=settings,
        now=_local_dt(2026, 6, 15, 10, 0),
        generator=generator,
    )

    assert result.enabled is False
    assert result.generated_weeks == []
    assert result.reviews == []
    assert calls == []


def test_sync_catches_up_missed_weeks_skips_empty_weeks_and_ignores_current_week(tmp_path):
    from backend.journal import load_all_entries, save_entry
    from backend.weekly_reviews import set_enabled, sync_completed_weeks

    journals_dir = tmp_path / "journals"
    settings = Settings(journals_dir=str(journals_dir), day_boundary_hour=4)
    set_enabled(journals_dir, True)

    # Week 1: 2026-05-18..2026-05-24 (has entry)
    # Week 2: 2026-05-25..2026-05-31 (EMPTY - must be skipped)
    # Week 3: 2026-06-01..2026-06-07 (has entry)
    # Week 4: 2026-06-08..2026-06-14 (IN PROGRESS at 2026-06-15 03:00 local)
    e1 = save_entry(_sample_entry(created_at=_local_dt(2026, 5, 20, 21, 0), title="May entry"), journals_dir)
    e3 = save_entry(_sample_entry(created_at=_local_dt(2026, 6, 3, 21, 0), title="June W1 entry"), journals_dir)
    e4 = save_entry(_sample_entry(created_at=_local_dt(2026, 6, 10, 21, 0), title="In-progress week"), journals_dir)

    generated_order: list[date] = []

    def generator(week_start, week_end, entries, _settings, **_kwargs):
        generated_order.append(week_start)
        return _fake_draft(week_start, week_end, entries)

    result = sync_completed_weeks(
        journals_dir,
        entries=[e1, e3, e4],
        settings=settings,
        now=_local_dt(2026, 6, 15, 3, 0),  # Still Sunday 2026-06-14 Journal Day
        generator=generator,
    )

    assert result.enabled is True
    assert generated_order == [date(2026, 5, 18), date(2026, 6, 1)]
    assert result.generated_weeks == [date(2026, 5, 18), date(2026, 6, 1)]
    assert [r.week_start for r in result.reviews] == [date(2026, 6, 1), date(2026, 5, 18)]

    # Stored separately from Entries: load_all_entries still sees only the 3 Entries.
    assert len(load_all_entries(journals_dir)) == 3
    assert (journals_dir / ".weekly-reviews" / "2026-05-18.json").is_file()
    assert (journals_dir / ".weekly-reviews" / "2026-06-01.json").is_file()

    # Running sync again after 04:00 generates only the newly completed week (2026-06-08).
    generated_order.clear()
    second = sync_completed_weeks(
        journals_dir,
        entries=[e1, e3, e4],
        settings=settings,
        now=_local_dt(2026, 6, 15, 4, 5),
        generator=generator,
    )
    assert generated_order == [date(2026, 6, 8)]
    assert [r.week_start for r in second.reviews] == [
        date(2026, 6, 8),
        date(2026, 6, 1),
        date(2026, 5, 18),
    ]


def test_delete_moves_review_to_trash_and_prevents_auto_regeneration(tmp_path):
    from backend.weekly_reviews import (
        delete_review,
        list_reviews,
        set_enabled,
        sync_completed_weeks,
    )

    journals_dir = tmp_path / "journals"
    settings = Settings(journals_dir=str(journals_dir), day_boundary_hour=4)
    set_enabled(journals_dir, True)
    entry = _sample_entry(created_at=_local_dt(2026, 6, 10, 21, 0))
    now = _local_dt(2026, 6, 15, 10, 0)

    def generator(week_start, week_end, entries, _settings, **_kwargs):
        return _fake_draft(week_start, week_end, entries)

    sync_completed_weeks(
        journals_dir,
        entries=[entry],
        settings=settings,
        now=now,
        generator=generator,
    )
    trashed = delete_review(journals_dir, date(2026, 6, 8))
    assert trashed is not None
    assert trashed.is_file()
    assert trashed.parent == journals_dir / ".weekly-reviews" / ".trash"
    assert list_reviews(journals_dir, entries=[entry], day_boundary_hour=4, now=now) == []

    # Subsequent catch-up must not recreate the deleted Weekly Review.
    calls = 0

    def counting_generator(week_start, week_end, entries, _settings, **_kwargs):
        nonlocal calls
        calls += 1
        return _fake_draft(week_start, week_end, entries)

    resync = sync_completed_weeks(
        journals_dir,
        entries=[entry],
        settings=settings,
        now=now,
        generator=counting_generator,
    )
    assert calls == 0
    assert resync.reviews == []


def test_outdated_detection_and_regeneration_refreshes_review(tmp_path):
    from backend.weekly_reviews import (
        NoSourceEntriesError,
        list_reviews,
        regenerate_review,
        set_enabled,
        sync_completed_weeks,
    )

    journals_dir = tmp_path / "journals"
    settings = Settings(journals_dir=str(journals_dir), day_boundary_hour=4)
    set_enabled(journals_dir, True)
    entry = _sample_entry(created_at=_local_dt(2026, 6, 10, 21, 0), title="Original")
    now = _local_dt(2026, 6, 15, 10, 0)

    def generator(week_start, week_end, entries, _settings, **_kwargs):
        return _fake_draft(week_start, week_end, entries)

    sync_completed_weeks(
        journals_dir,
        entries=[entry],
        settings=settings,
        now=now,
        generator=generator,
    )

    # Editing the entry changes its fingerprint → review becomes outdated.
    edited = entry.model_copy(update={"title": "Edited title"})
    reviews = list_reviews(journals_dir, entries=[edited], day_boundary_hour=4, now=now)
    assert len(reviews) == 1
    assert reviews[0].outdated is True
    assert reviews[0].outdated_at is not None

    # Regenerating clears outdated and picks up the new entry content.
    regenerated = regenerate_review(
        journals_dir,
        date(2026, 6, 8),
        entries=[edited],
        settings=settings,
        now=now,
        generator=generator,
    )
    assert regenerated.outdated is False
    assert regenerated.outdated_at is None
    assert regenerated.highlights == ["Edited title"]

    # Regenerating when no Entries remain in that week fails cleanly.
    with pytest.raises(NoSourceEntriesError):
        regenerate_review(
            journals_dir,
            date(2026, 6, 8),
            entries=[],
            settings=settings,
            now=now,
            generator=generator,
        )


def _mock_llm_transport(
    *,
    review_title_prefix: str = "Weekly Review",
    draft_title: str = "Reprocessed Title",
    call_counter: list[str] | None = None,
) -> httpx.MockTransport:
    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path.endswith("/health"):
            return httpx.Response(200, json={"status": "ok"})
        body = json.loads(request.content.decode("utf-8"))
        schema_name = body["response_format"]["json_schema"]["name"]
        if call_counter is not None:
            call_counter.append(schema_name)
        if schema_name == "weekly_review":
            content = json.dumps(
                {
                    "title": f"{review_title_prefix} #{len(call_counter or [])}",
                    "overview": "A grounded synthesis of the week's Entries.",
                    "themes": ["routine", "clarity"],
                    "highlights": ["Stayed steady through a busy stretch."],
                    "open_threads": ["Follow up on weekend plans."],
                }
            )
            return httpx.Response(200, json={"choices": [{"message": {"content": content}}]})
        content = json.dumps(
            {
                "title": draft_title,
                "summary": "Re-processed summary from the original transcript.",
                "mood": "reflective",
                "tags": ["work", "walk", "evening"],
                "action_items": [],
            }
        )
        return httpx.Response(200, json={"choices": [{"message": {"content": content}}]})

    return httpx.MockTransport(handler)


def _api_client(
    monkeypatch,
    *,
    journals_dir,
    now: datetime,
    weekly_reviews_enabled: bool = False,
    day_boundary_hour: int = 4,
    transport: httpx.BaseTransport | None = None,
):
    from fastapi.testclient import TestClient

    from backend import main

    monkeypatch.setattr(main, "_load_transcriber", lambda _settings: None)
    monkeypatch.setattr(main, "_current_time", lambda: now)
    settings = Settings(
        journals_dir=str(journals_dir),
        day_boundary_hour=day_boundary_hour,
        weekly_reviews_enabled=weekly_reviews_enabled,
    )
    app = main.create_app(
        settings,
        llm_transport=transport or _mock_llm_transport(),
    )
    return TestClient(app)


def test_api_weekly_reviews_opt_in_and_disabled_hides_and_skips_generation(monkeypatch, tmp_path):
    from backend.journal import save_entry

    journals_dir = tmp_path / "journals"
    save_entry(_sample_entry(created_at=_local_dt(2026, 6, 10, 21, 0)), journals_dir)
    calls: list[str] = []
    transport = _mock_llm_transport(call_counter=calls)
    now = _local_dt(2026, 6, 15, 10, 0)

    with _api_client(monkeypatch, journals_dir=journals_dir, now=now, transport=transport) as client:
        assert client.get("/weekly-reviews/settings").json() == {"enabled": False}
        assert client.get("/weekly-reviews").json() == {"enabled": False, "reviews": []}

        sync_resp = client.post("/weekly-reviews/sync")
        assert sync_resp.status_code == 200
        assert sync_resp.json() == {
            "enabled": False,
            "generated_weeks": [],
            "reviews": [],
            "error": None,
        }
        assert calls == []

        regen_resp = client.post(
            "/weekly-reviews/2026-06-08/regenerate",
            json={"confirmed": True},
        )
        assert regen_resp.status_code == 403
        assert regen_resp.json()["error"]["code"] == "WEEKLY_REVIEWS_DISABLED"

        # Opt in, sync, then opt out again -> reviews hidden when disabled.
        assert client.put("/weekly-reviews/settings", json={"enabled": True}).json() == {
            "enabled": True
        }
        sync_enabled = client.post("/weekly-reviews/sync")
        assert sync_enabled.status_code == 200
        assert sync_enabled.json()["generated_weeks"] == ["2026-06-08"]
        assert len(sync_enabled.json()["reviews"]) == 1
        assert sync_enabled.json()["reviews"][0]["is_model_interpretation"] is True
        assert sync_enabled.json()["reviews"][0]["interpretation_label"] == "Model interpretation"

        assert client.put("/weekly-reviews/settings", json={"enabled": False}).json() == {
            "enabled": False
        }
        assert client.get("/weekly-reviews").json() == {"enabled": False, "reviews": []}


def test_api_startup_catches_up_when_enabled_and_isolates_streaks_and_entries(monkeypatch, tmp_path):
    from backend.journal import save_entry

    journals_dir = tmp_path / "journals"
    # Completed week 2026-06-01..2026-06-07 (has 1 entry)
    save_entry(_sample_entry(created_at=_local_dt(2026, 6, 3, 21, 0), title="Early June"), journals_dir)
    # Completed week 2026-06-08..2026-06-14 (empty -> skipped)
    # Current Journal Day 2026-06-15 (no entry today -> streak must be 0!)
    now = _local_dt(2026, 6, 15, 10, 0)
    calls: list[str] = []
    transport = _mock_llm_transport(call_counter=calls)

    with _api_client(
        monkeypatch,
        journals_dir=journals_dir,
        now=now,
        weekly_reviews_enabled=True,
        transport=transport,
    ) as client:
        # Startup lifespan should have generated the 2026-06-01 review automatically.
        reviews_resp = client.get("/weekly-reviews")
        assert reviews_resp.status_code == 200
        reviews = reviews_resp.json()["reviews"]
        assert [r["week_start"] for r in reviews] == ["2026-06-01"]
        assert calls == ["weekly_review"]

        # Weekly Reviews are stored separately and never appear in /entries or affect Streaks.
        entries_resp = client.get("/entries")
        assert entries_resp.status_code == 200
        assert len(entries_resp.json()) == 1

        insights_resp = client.get("/insights")
        assert insights_resp.status_code == 200
        insights = insights_resp.json()
        assert insights["total_entries"] == 1
        assert insights["current_streak"] == 0


def test_api_marks_outdated_on_edit_reprocess_add_and_delete(monkeypatch, tmp_path):
    from backend.journal import save_entry

    journals_dir = tmp_path / "journals"
    e1 = save_entry(
        _sample_entry(created_at=_local_dt(2026, 6, 9, 21, 0), title="Tuesday entry"),
        journals_dir,
    )
    e2 = save_entry(
        _sample_entry(created_at=_local_dt(2026, 6, 11, 21, 0), title="Thursday entry"),
        journals_dir,
    )
    now = _local_dt(2026, 6, 15, 10, 0)
    calls: list[str] = []
    transport = _mock_llm_transport(call_counter=calls)

    with _api_client(
        monkeypatch,
        journals_dir=journals_dir,
        now=now,
        weekly_reviews_enabled=True,
        transport=transport,
    ) as client:
        review = client.get("/weekly-reviews").json()["reviews"][0]
        assert review["outdated"] is False

        # 1. Edit marks outdated.
        patch_resp = client.patch(f"/entries/{e1.id}", json={"title": "Updated Tuesday"})
        assert patch_resp.status_code == 200
        assert client.get("/weekly-reviews").json()["reviews"][0]["outdated"] is True

        # Regenerate with confirmation clears outdated.
        regen = client.post(
            "/weekly-reviews/2026-06-08/regenerate",
            json={"confirmed": True},
        )
        assert regen.status_code == 200
        assert regen.json()["outdated"] is False

        # 2. Re-process preview alone does not mutate the Entry; applying the
        # re-processed Draft via PATCH marks the Weekly Review outdated.
        reprocess = client.post(f"/entries/{e1.id}/reprocess")
        assert reprocess.status_code == 200
        assert client.get("/weekly-reviews").json()["reviews"][0]["outdated"] is False
        applied_reprocess = client.patch(f"/entries/{e1.id}", json=reprocess.json())
        assert applied_reprocess.status_code == 200
        assert client.get("/weekly-reviews").json()["reviews"][0]["outdated"] is True

        # Regenerate clears outdated again.
        regen2 = client.post(
            "/weekly-reviews/2026-06-08/regenerate",
            json={"confirmed": True},
        )
        assert regen2.status_code == 200
        assert regen2.json()["outdated"] is False

        # 3. Delete marks outdated.
        delete_resp = client.delete(f"/entries/{e2.id}")
        assert delete_resp.status_code == 200
        assert client.get("/weekly-reviews").json()["reviews"][0]["outdated"] is True

        # Regenerate clears outdated again.
        regen3 = client.post(
            "/weekly-reviews/2026-06-08/regenerate",
            json={"confirmed": True},
        )
        assert regen3.status_code == 200
        assert regen3.json()["outdated"] is False

        # 4. Adding a new Entry into that week marks outdated.
        # Simulate an Entry saved with created_at falling inside 2026-06-08..2026-06-14
        # (e.g. via POST /entries when clock is inside that week).
        from backend import main

        monkeypatch.setattr(main, "_current_time", lambda: _local_dt(2026, 6, 12, 21, 0))
        create_resp = client.post(
            "/entries",
            json={
                "title": "Friday entry",
                "summary": "A newly added entry in that week.",
                "mood": "hopeful",
                "tags": ["work", "rest", "walk"],
                "action_items": [],
                "raw_transcript": "Adding another entry to the same week.",
                "audio_duration_seconds": 15.0,
            },
        )
        assert create_resp.status_code == 201
        assert client.get("/weekly-reviews").json()["reviews"][0]["outdated"] is True


def test_api_regenerate_requires_confirmation_delete_works_and_edit_is_disallowed(
    monkeypatch, tmp_path
):
    from backend.journal import save_entry

    journals_dir = tmp_path / "journals"
    save_entry(_sample_entry(created_at=_local_dt(2026, 6, 10, 21, 0)), journals_dir)
    now = _local_dt(2026, 6, 15, 10, 0)
    calls: list[str] = []
    transport = _mock_llm_transport(call_counter=calls)

    with _api_client(
        monkeypatch,
        journals_dir=journals_dir,
        now=now,
        weekly_reviews_enabled=True,
        transport=transport,
    ) as client:
        assert calls == ["weekly_review"]

        # Regenerate without confirmation is rejected and does not call the LLM.
        unconfirmed = client.post(
            "/weekly-reviews/2026-06-08/regenerate",
            json={"confirmed": False},
        )
        assert unconfirmed.status_code == 409
        assert unconfirmed.json()["error"]["code"] == "CONFIRMATION_REQUIRED"
        assert calls == ["weekly_review"]

        # Direct editing of Weekly Reviews is not allowed.
        patch_resp = client.patch(
            "/weekly-reviews/2026-06-08",
            json={"title": "Manual edit"},
        )
        assert patch_resp.status_code == 405
        put_resp = client.put(
            "/weekly-reviews/2026-06-08",
            json={"title": "Manual edit"},
        )
        assert put_resp.status_code == 405

        # Confirmed regeneration succeeds.
        confirmed = client.post(
            "/weekly-reviews/2026-06-08/regenerate",
            json={"confirmed": True},
        )
        assert confirmed.status_code == 200
        assert len(calls) == 2

        # Deleting removes the Weekly Review and prevents auto-regeneration.
        deleted = client.delete("/weekly-reviews/2026-06-08")
        assert deleted.status_code == 200
        assert deleted.json() == {"week_start": "2026-06-08", "status": "deleted"}
        assert client.get("/weekly-reviews").json()["reviews"] == []

        resync = client.post("/weekly-reviews/sync")
        assert resync.status_code == 200
        assert resync.json()["reviews"] == []
        assert len(calls) == 2
