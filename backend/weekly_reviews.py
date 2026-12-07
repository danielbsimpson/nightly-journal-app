"""Storage, Monday–Sunday Journal Day boundaries, catch-up, and lifecycle for Weekly Reviews.

Weekly Reviews are opt-in model interpretations spanning Monday–Sunday Journal
Days (ADR 0002). They are stored in ``<journals_dir>/.weekly-reviews/`` —
strictly separate from ``<journals_dir>/*.json`` Entries — so they are never
indexed as Entries and never count toward a Streak.
"""

from __future__ import annotations

import hashlib
import json
import logging
import os
import shutil
import tempfile
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from datetime import date, datetime, timedelta, timezone
from pathlib import Path
from typing import Any

import httpx
from pydantic import ValidationError

from backend.config import Settings
from backend.journal import journal_day_for
from backend.llm import LLMUnavailableError, ProcessingError, generate_weekly_review
from backend.models import Entry, WeeklyReview, WeeklyReviewDraft

logger = logging.getLogger(__name__)

_UTC = timezone.utc  # noqa: UP017
_REVIEWS_DIRNAME = ".weekly-reviews"
_STATE_FILENAME = "state.json"


class NoSourceEntriesError(ValueError):
    """Raised when regenerating a Weekly Review whose week has no Entries."""


@dataclass(frozen=True)
class WeeklyReviewSyncResult:
    """Outcome of a Weekly Review catch-up pass."""

    enabled: bool
    generated_weeks: list[date]
    reviews: list[WeeklyReview]
    error: str | None = None


def weekly_reviews_dir(journals_dir: Path) -> Path:
    """Return the dedicated directory where Weekly Reviews are stored."""

    return journals_dir / _REVIEWS_DIRNAME


def initialize_weekly_reviews_directories(journals_dir: Path) -> Path:
    """Create the Weekly Reviews directory and its recoverable trash folder."""

    root = weekly_reviews_dir(journals_dir)
    root.mkdir(parents=True, exist_ok=True)
    (root / ".trash").mkdir(exist_ok=True)
    return root


def week_start_for(journal_day: date) -> date:
    """Return the Monday starting the Monday–Sunday week containing ``journal_day``."""

    return journal_day - timedelta(days=journal_day.weekday())


def week_end_for(week_start: date) -> date:
    """Return the Sunday ending the Monday–Sunday week starting on ``week_start``."""

    if week_start.weekday() != 0:
        raise ValueError("week_start must be a Monday")
    return week_start + timedelta(days=6)


def is_week_completed(
    week_start: date,
    *,
    now: datetime,
    day_boundary_hour: int = 4,
) -> bool:
    """Return True when the Sunday Journal Day of ``week_start`` has fully ended."""

    current_day = journal_day_for(now, day_boundary_hour)
    return week_end_for(week_start) < current_day


def group_entries_by_week(
    entries: Sequence[Entry],
    *,
    day_boundary_hour: int = 4,
) -> dict[date, list[tuple[date, Entry]]]:
    """Bucket Entries by Monday–Sunday Journal Day week, ordered chronologically."""

    chronological = sorted(entries, key=lambda item: (item.created_at, str(item.id)))
    grouped: dict[date, list[tuple[date, Entry]]] = {}
    for entry in chronological:
        day = journal_day_for(entry.created_at, day_boundary_hour)
        start = week_start_for(day)
        grouped.setdefault(start, []).append((day, entry))
    return dict(sorted(grouped.items()))


def compute_source_fingerprint(week_entries: Sequence[tuple[date, Entry]]) -> str:
    """Compute a deterministic fingerprint over all source Entries in a week."""

    ordered = sorted(week_entries, key=lambda pair: (pair[1].created_at, str(pair[1].id)))
    canonical = [
        {
            "id": str(entry.id),
            "journal_day": day.isoformat(),
            "created_at": entry.created_at.astimezone(_UTC).isoformat(),
            "edited_at": (
                entry.edited_at.astimezone(_UTC).isoformat()
                if entry.edited_at is not None
                else None
            ),
            "title": entry.title,
            "summary": entry.summary,
            "mood": entry.mood.value,
            "tags": list(entry.tags),
            "action_items": list(entry.action_items),
            "prompt": entry.prompt,
            "raw_transcript": entry.raw_transcript,
        }
        for day, entry in ordered
    ]
    encoded = json.dumps(canonical, sort_keys=True, separators=(",", ":")).encode("utf-8")
    return hashlib.sha256(encoded).hexdigest()


def _state_path(journals_dir: Path) -> Path:
    return weekly_reviews_dir(journals_dir) / _STATE_FILENAME


def _review_path(journals_dir: Path, week_start: date) -> Path:
    return weekly_reviews_dir(journals_dir) / f"{week_start.isoformat()}.json"


def _write_text_atomically(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    descriptor, tmp_name = tempfile.mkstemp(
        dir=path.parent,
        prefix=f".{path.stem}.",
        suffix=".tmp",
    )
    tmp_path = Path(tmp_name)
    try:
        with os.fdopen(descriptor, "w", encoding="utf-8", newline="\n") as handle:
            handle.write(text)
        os.replace(tmp_path, path)
    except BaseException:
        tmp_path.unlink(missing_ok=True)
        raise


def _load_state(journals_dir: Path) -> dict[str, Any]:
    path = _state_path(journals_dir)
    if not path.is_file():
        return {"enabled": None, "deleted_weeks": []}
    try:
        raw = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        logger.warning("Ignoring unreadable Weekly Review state file: %s", path)
        return {"enabled": None, "deleted_weeks": []}
    if not isinstance(raw, dict):
        return {"enabled": None, "deleted_weeks": []}
    enabled = raw.get("enabled")
    if not isinstance(enabled, bool):
        enabled = None
    raw_deleted = raw.get("deleted_weeks", [])
    deleted_weeks = (
        sorted({item for item in raw_deleted if isinstance(item, str) and item})
        if isinstance(raw_deleted, list)
        else []
    )
    return {"enabled": enabled, "deleted_weeks": deleted_weeks}


def _save_state(journals_dir: Path, state: dict[str, Any]) -> None:
    initialize_weekly_reviews_directories(journals_dir)
    payload = {
        "enabled": state.get("enabled"),
        "deleted_weeks": sorted(set(state.get("deleted_weeks", []))),
    }
    _write_text_atomically(
        _state_path(journals_dir),
        json.dumps(payload, indent=2) + "\n",
    )


def is_enabled(journals_dir: Path, *, default_enabled: bool = False) -> bool:
    """Return whether opt-in Weekly Reviews are currently enabled."""

    state = _load_state(journals_dir)
    if isinstance(state["enabled"], bool):
        return state["enabled"]
    return default_enabled


def set_enabled(journals_dir: Path, enabled: bool) -> bool:
    """Persist the Author's opt-in preference for Weekly Reviews."""

    state = _load_state(journals_dir)
    state["enabled"] = bool(enabled)
    _save_state(journals_dir, state)
    return state["enabled"]


def _read_review_file(path: Path) -> WeeklyReview | None:
    if not path.is_file() or path.name == _STATE_FILENAME:
        return None
    try:
        return WeeklyReview.model_validate_json(path.read_text(encoding="utf-8"))
    except (OSError, ValidationError):
        logger.warning("Skipping unreadable or invalid Weekly Review file: %s", path)
        return None


def _save_review(journals_dir: Path, review: WeeklyReview) -> WeeklyReview:
    initialize_weekly_reviews_directories(journals_dir)
    path = _review_path(journals_dir, review.week_start)
    _write_text_atomically(path, review.model_dump_json(indent=2) + "\n")
    return review


def _reconcile_outdated(
    journals_dir: Path,
    review: WeeklyReview,
    week_entries: Sequence[tuple[date, Entry]],
    *,
    now: datetime,
) -> WeeklyReview:
    if review.outdated:
        return review
    current_fingerprint = compute_source_fingerprint(week_entries)
    if current_fingerprint == review.source_fingerprint:
        return review
    updated = review.model_copy(
        update={
            "outdated": True,
            "outdated_at": now.astimezone(_UTC),
        }
    )
    return _save_review(journals_dir, updated)


def load_review(journals_dir: Path, week_start: date) -> WeeklyReview | None:
    """Load a single stored Weekly Review by its Monday ``week_start``."""

    if week_start.weekday() != 0:
        return None
    return _read_review_file(_review_path(journals_dir, week_start))


def list_reviews(
    journals_dir: Path,
    *,
    entries: Sequence[Entry],
    day_boundary_hour: int = 4,
    now: datetime | None = None,
) -> list[WeeklyReview]:
    """Return all stored Weekly Reviews newest-first, reconciling outdated status."""

    root = weekly_reviews_dir(journals_dir)
    if not root.is_dir():
        return []

    reference_time = now or datetime.now(_UTC)
    grouped = group_entries_by_week(entries, day_boundary_hour=day_boundary_hour)

    reviews: list[WeeklyReview] = []
    for path in sorted(root.glob("*.json")):
        if path.name == _STATE_FILENAME:
            continue
        review = _read_review_file(path)
        if review is None:
            continue
        reconciled = _reconcile_outdated(
            journals_dir,
            review,
            grouped.get(review.week_start, ()),
            now=reference_time,
        )
        reviews.append(reconciled)

    reviews.sort(key=lambda item: item.week_start, reverse=True)
    return reviews


def mark_week_outdated(
    journals_dir: Path,
    week_start: date,
    *,
    now: datetime | None = None,
) -> WeeklyReview | None:
    """Mark an existing Weekly Review outdated after a source Entry changes."""

    existing = load_review(journals_dir, week_start)
    if existing is None:
        return None
    if existing.outdated:
        return existing
    reference_time = (now or datetime.now(_UTC)).astimezone(_UTC)
    updated = existing.model_copy(
        update={
            "outdated": True,
            "outdated_at": reference_time,
        }
    )
    return _save_review(journals_dir, updated)


def _build_review(
    week_start: date,
    week_entries: Sequence[tuple[date, Entry]],
    draft: WeeklyReviewDraft,
    *,
    now: datetime,
) -> WeeklyReview:
    ordered = sorted(week_entries, key=lambda pair: (pair[1].created_at, str(pair[1].id)))
    entry_ids = [entry.id for _, entry in ordered]
    return WeeklyReview(
        week_start=week_start,
        week_end=week_end_for(week_start),
        generated_at=now.astimezone(_UTC),
        title=draft.title,
        overview=draft.overview,
        themes=draft.themes,
        highlights=draft.highlights,
        open_threads=draft.open_threads,
        source_entry_ids=entry_ids,
        source_entry_count=len(entry_ids),
        source_fingerprint=compute_source_fingerprint(ordered),
        outdated=False,
        outdated_at=None,
    )


def _invoke_generator(
    week_start: date,
    week_end: date,
    week_entries: Sequence[tuple[date, Entry]],
    settings: Settings,
    *,
    transport: httpx.BaseTransport | None = None,
    generator: Callable[..., WeeklyReviewDraft] | None = None,
) -> WeeklyReviewDraft:
    fn = generator or generate_weekly_review
    return fn(week_start, week_end, week_entries, settings, transport=transport)


def sync_completed_weeks(
    journals_dir: Path,
    *,
    entries: Sequence[Entry],
    settings: Settings,
    now: datetime | None = None,
    transport: httpx.BaseTransport | None = None,
    generator: Callable[..., WeeklyReviewDraft] | None = None,
) -> WeeklyReviewSyncResult:
    """Catch up Weekly Reviews for all completed Monday–Sunday weeks with Entries.

    When Weekly Reviews are disabled, this is a no-op that never calls the model.
    Completed weeks with zero Entries and weeks explicitly deleted by the Author
    are skipped. Model errors are caught and returned cleanly so opening the app
    is never blocked (ADR 0003).
    """

    enabled = is_enabled(
        journals_dir,
        default_enabled=settings.weekly_reviews_enabled,
    )
    if not enabled:
        return WeeklyReviewSyncResult(
            enabled=False,
            generated_weeks=[],
            reviews=[],
            error=None,
        )

    reference_time = now or datetime.now(_UTC)
    day_boundary_hour = settings.day_boundary_hour
    grouped = group_entries_by_week(entries, day_boundary_hour=day_boundary_hour)
    state = _load_state(journals_dir)
    deleted_weeks = set(state["deleted_weeks"])

    generated_weeks: list[date] = []
    error_message: str | None = None

    for week_start, week_entries in grouped.items():
        if not week_entries:
            continue
        if not is_week_completed(
            week_start,
            now=reference_time,
            day_boundary_hour=day_boundary_hour,
        ):
            continue
        if week_start.isoformat() in deleted_weeks:
            continue
        if load_review(journals_dir, week_start) is not None:
            continue

        week_end = week_end_for(week_start)
        try:
            draft = _invoke_generator(
                week_start,
                week_end,
                week_entries,
                settings,
                transport=transport,
                generator=generator,
            )
        except LLMUnavailableError as error:
            logger.warning(
                "Could not generate Weekly Review for %s..%s: %s",
                week_start,
                week_end,
                error,
            )
            error_message = str(error)
            break
        except ProcessingError as error:
            logger.warning(
                "Could not generate Weekly Review for %s..%s: %s",
                week_start,
                week_end,
                error,
            )
            error_message = str(error)
            continue

        review = _build_review(week_start, week_entries, draft, now=reference_time)
        _save_review(journals_dir, review)
        generated_weeks.append(week_start)

    reviews = list_reviews(
        journals_dir,
        entries=entries,
        day_boundary_hour=day_boundary_hour,
        now=reference_time,
    )
    return WeeklyReviewSyncResult(
        enabled=True,
        generated_weeks=generated_weeks,
        reviews=reviews,
        error=error_message,
    )


def regenerate_review(
    journals_dir: Path,
    week_start: date,
    *,
    entries: Sequence[Entry],
    settings: Settings,
    now: datetime | None = None,
    transport: httpx.BaseTransport | None = None,
    generator: Callable[..., WeeklyReviewDraft] | None = None,
) -> WeeklyReview:
    """Regenerate the Weekly Review for ``week_start`` from its current Entries."""

    week_end = week_end_for(week_start)
    reference_time = now or datetime.now(_UTC)
    grouped = group_entries_by_week(
        entries,
        day_boundary_hour=settings.day_boundary_hour,
    )
    week_entries = grouped.get(week_start, [])
    if not week_entries:
        raise NoSourceEntriesError(
            "Cannot regenerate this Weekly Review because no Entries remain in that week."
        )

    draft = _invoke_generator(
        week_start,
        week_end,
        week_entries,
        settings,
        transport=transport,
        generator=generator,
    )
    review = _build_review(week_start, week_entries, draft, now=reference_time)
    _save_review(journals_dir, review)

    state = _load_state(journals_dir)
    week_key = week_start.isoformat()
    if week_key in state["deleted_weeks"]:
        state["deleted_weeks"] = [w for w in state["deleted_weeks"] if w != week_key]
        _save_state(journals_dir, state)

    return review


def _unique_trash_destination(trash_dir: Path, filename: str) -> Path:
    candidate = trash_dir / filename
    if not candidate.exists():
        return candidate
    stem = Path(filename).stem
    suffix = Path(filename).suffix
    counter = 1
    while True:
        numbered = trash_dir / f"{stem}_{counter}{suffix}"
        if not numbered.exists():
            return numbered
        counter += 1


def delete_review(journals_dir: Path, week_start: date) -> Path | None:
    """Move a Weekly Review to ``.weekly-reviews/.trash`` and prevent auto-regeneration."""

    if week_start.weekday() != 0:
        return None
    source_path = _review_path(journals_dir, week_start)
    if not source_path.is_file():
        return None

    root = initialize_weekly_reviews_directories(journals_dir)
    destination = _unique_trash_destination(root / ".trash", source_path.name)
    shutil.move(str(source_path), str(destination))

    state = _load_state(journals_dir)
    week_key = week_start.isoformat()
    if week_key not in state["deleted_weeks"]:
        state["deleted_weeks"].append(week_key)
        _save_state(journals_dir, state)

    return destination
