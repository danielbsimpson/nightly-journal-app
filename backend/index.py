"""Derived in-memory Entry index built from JSON files at startup.

The files in ``journals/`` remain the single source of truth; this index holds
only lightweight metadata in memory so listing Entries never re-reads every file
or loads every Transcript.
"""

from __future__ import annotations

from collections import Counter
from dataclasses import dataclass
from datetime import date, datetime, timedelta, timezone
from pathlib import Path
from uuid import UUID

from backend.journal import journal_day_for, load_all_entries
from backend.models import Entry, EntryMetadata, Insights, Mood, MoodPoint, TagCount


@dataclass(frozen=True)
class _IndexedEntry:
    id: UUID
    created_at: datetime
    edited_at: datetime | None
    title: str
    summary: str
    mood: Mood
    tags: tuple[str, ...]
    audio_duration_seconds: float
    word_count: int

    @classmethod
    def from_entry(cls, entry: Entry) -> _IndexedEntry:
        return cls(
            id=entry.id,
            created_at=entry.created_at,
            edited_at=entry.edited_at,
            title=entry.title,
            summary=entry.summary,
            mood=entry.mood,
            tags=tuple(entry.tags),
            audio_duration_seconds=entry.audio_duration_seconds,
            word_count=len(entry.raw_transcript.split()),
        )

    def matches_query(self, terms: tuple[str, ...]) -> bool:
        if not terms:
            return True
        haystack = f"{self.title}\n{self.summary}".lower()
        return all(term in haystack for term in terms)

    def to_metadata(self, day_boundary_hour: int) -> EntryMetadata:
        return EntryMetadata(
            id=self.id,
            created_at=self.created_at,
            edited_at=self.edited_at,
            journal_day=journal_day_for(self.created_at, day_boundary_hour),
            title=self.title,
            mood=self.mood,
            tags=list(self.tags),
            audio_duration_seconds=self.audio_duration_seconds,
        )


class EntryIndex:
    """In-memory metadata index rebuilt at startup and updated on writes."""

    def __init__(self) -> None:
        self._entries: dict[UUID, _IndexedEntry] = {}

    def rebuild(self, journals_dir: Path) -> int:
        """Scan ``journals_dir`` and replace the in-memory index from disk."""

        self._entries = {
            entry.id: _IndexedEntry.from_entry(entry)
            for entry in load_all_entries(journals_dir)
        }
        return len(self._entries)

    def add(self, entry: Entry) -> None:
        """Insert or update a single Entry's metadata in the index."""

        self._entries[entry.id] = _IndexedEntry.from_entry(entry)

    def remove(self, entry_id: UUID) -> bool:
        """Remove an Entry from the index if present."""

        return self._entries.pop(entry_id, None) is not None

    def list_entries(
        self,
        day_boundary_hour: int = 4,
        *,
        query: str | None = None,
        tag: str | None = None,
    ) -> list[EntryMetadata]:
        """Return Entry metadata ordered newest-first with derived Journal Days."""

        terms = tuple((query or "").strip().lower().split())
        normalized_tag = (tag or "").strip().lower()
        matched = [
            item
            for item in self._entries.values()
            if (not normalized_tag or normalized_tag in item.tags)
            and item.matches_query(terms)
        ]
        ordered = sorted(
            matched,
            key=lambda item: (item.created_at, str(item.id)),
            reverse=True,
        )
        return [item.to_metadata(day_boundary_hour) for item in ordered]

    def list_tags(self) -> list[str]:
        """Return unique Tags across active Entries, most frequent first."""

        counts: Counter[str] = Counter()
        for entry in self._entries.values():
            counts.update(entry.tags)
        return [tag for tag, _ in sorted(counts.items(), key=lambda pair: (-pair[1], pair[0]))]

    def preferred_tags(self) -> list[str]:
        """Return the Author's preferred Tag vocabulary for LLM prompting."""

        return self.list_tags()

    def insights(
        self,
        day_boundary_hour: int = 4,
        *,
        now: datetime | None = None,
    ) -> Insights:
        """Compute Mood over time, frequent Tags, totals, and Streak."""

        reference_time = now or datetime.now(timezone.utc)  # noqa: UP017
        current_day = journal_day_for(reference_time, day_boundary_hour)

        chronological = sorted(
            self._entries.values(),
            key=lambda item: (item.created_at, str(item.id)),
        )

        mood_over_time: list[MoodPoint] = []
        journal_days: set[date] = set()
        tag_counts: Counter[str] = Counter()
        total_words = 0

        for item in chronological:
            entry_day = journal_day_for(item.created_at, day_boundary_hour)
            journal_days.add(entry_day)
            tag_counts.update(item.tags)
            total_words += item.word_count
            mood_over_time.append(
                MoodPoint(
                    entry_id=item.id,
                    journal_day=entry_day,
                    created_at=item.created_at,
                    title=item.title,
                    mood=item.mood,
                )
            )

        frequent_tags = [
            TagCount(tag=tag, count=count)
            for tag, count in sorted(tag_counts.items(), key=lambda pair: (-pair[1], pair[0]))
        ]

        return Insights(
            total_entries=len(chronological),
            total_words=total_words,
            current_streak=_compute_streak(journal_days, current_day),
            current_journal_day=current_day,
            mood_over_time=mood_over_time,
            frequent_tags=frequent_tags,
        )


def _compute_streak(journal_days: set[date], current_journal_day: date) -> int:
    """Count consecutive Journal Days with Entries, preserving an active Streak
    while the current Journal Day has not yet ended unwritten.
    """

    if current_journal_day in journal_days:
        cursor = current_journal_day
    elif (current_journal_day - timedelta(days=1)) in journal_days:
        cursor = current_journal_day - timedelta(days=1)
    else:
        return 0

    streak = 0
    while cursor in journal_days:
        streak += 1
        cursor -= timedelta(days=1)
    return streak
