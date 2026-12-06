"""Pydantic data models for the Voice Journal backend.

``Mood`` is a closed vocabulary fixed in code — not configurable — so the mood
chart keeps a stable axis across every entry ever written (see README,
"Mood vocabulary"). Each mood carries a valence of −1 / 0 / +1, which orders
the chart; it is not a score of the Author's day.

``Draft`` is what ``/process`` returns: a processed Entry the Author has not
yet committed. It lives only in the browser until saved via ``POST /entries``.
"""

from __future__ import annotations

from datetime import date, datetime, timezone
from enum import Enum
from uuid import UUID, uuid4

from pydantic import (
    BaseModel,
    ConfigDict,
    Field,
    computed_field,
    field_validator,
    model_validator,
)


class Mood(str, Enum):
    """The emotional tone of an Entry, from a fixed, closed set."""

    GRATEFUL = "grateful"
    EXCITED = "excited"
    HOPEFUL = "hopeful"
    REFLECTIVE = "reflective"
    NEUTRAL = "neutral"
    ANXIOUS = "anxious"
    FRUSTRATED = "frustrated"
    SAD = "sad"

    @property
    def valence(self) -> int:
        """Whether this mood is negative (−1), neutral (0), or positive (+1)."""

        return _VALENCE[self]


_VALENCE: dict[Mood, int] = {
    Mood.GRATEFUL: 1,
    Mood.EXCITED: 1,
    Mood.HOPEFUL: 1,
    Mood.REFLECTIVE: 0,
    Mood.NEUTRAL: 0,
    Mood.ANXIOUS: -1,
    Mood.FRUSTRATED: -1,
    Mood.SAD: -1,
}


class Draft(BaseModel):
    """A processed Entry awaiting the Author's review — never written to disk."""

    title: str = Field(min_length=1)
    summary: str = Field(min_length=1)
    mood: Mood
    tags: list[str] = Field(min_length=3, max_length=5)
    action_items: list[str] = Field(default_factory=list)

    @field_validator("title", "summary")
    @classmethod
    def _must_not_be_blank(cls, value: str) -> str:
        if not value.strip():
            raise ValueError("must not be blank")
        return value

    @field_validator("tags")
    @classmethod
    def _lowercase_tags(cls, tags: list[str]) -> list[str]:
        return [tag.lower() for tag in tags]


class EntryCreate(Draft):
    """A reviewed Draft submitted for durable storage."""

    raw_transcript: str = Field(min_length=1)
    audio_duration_seconds: float = Field(gt=0, allow_inf_nan=False)

    @field_validator("raw_transcript")
    @classmethod
    def _transcript_must_not_be_blank(cls, value: str) -> str:
        if not value.strip():
            raise ValueError("must not be blank")
        return value


class Entry(EntryCreate):
    """A saved Entry with server-generated identity and timestamps."""

    id: UUID = Field(default_factory=uuid4)
    # datetime.UTC is unavailable on the documented Python 3.10 minimum.
    created_at: datetime = Field(
        default_factory=lambda: datetime.now(timezone.utc)  # noqa: UP017
    )
    edited_at: datetime | None = None


class EntryUpdate(BaseModel):
    """Editable model-derived fields accepted by ``PATCH /entries/{id}``.

    Immutable record fields (``raw_transcript``, ``id``, ``created_at``,
    ``audio_duration_seconds``) and server-managed ``edited_at`` are forbidden.
    """

    model_config = ConfigDict(extra="forbid")

    title: str | None = Field(default=None, min_length=1)
    summary: str | None = Field(default=None, min_length=1)
    mood: Mood | None = None
    tags: list[str] | None = Field(default=None, min_length=3, max_length=5)
    action_items: list[str] | None = None

    @field_validator("title", "summary")
    @classmethod
    def _must_not_be_blank(cls, value: str | None) -> str | None:
        if value is not None and not value.strip():
            raise ValueError("must not be blank")
        return value

    @field_validator("tags")
    @classmethod
    def _normalize_tags(cls, tags: list[str] | None) -> list[str] | None:
        if tags is None:
            return None
        cleaned: list[str] = []
        for tag in tags:
            stripped = tag.strip().lower()
            if not stripped:
                raise ValueError("tags must not be blank")
            cleaned.append(stripped)
        return cleaned

    @field_validator("action_items")
    @classmethod
    def _validate_action_items(cls, items: list[str] | None) -> list[str] | None:
        if items is None:
            return None
        cleaned: list[str] = []
        for item in items:
            stripped = item.strip()
            if not stripped:
                raise ValueError("action items must not be blank")
            cleaned.append(stripped)
        return cleaned

    @model_validator(mode="after")
    def _require_non_empty_non_null_patch(self) -> EntryUpdate:
        if not self.model_fields_set:
            raise ValueError("at least one editable field must be provided")
        for field_name in self.model_fields_set:
            if getattr(self, field_name) is None:
                raise ValueError(f"{field_name} must not be null")
        return self


class EntryMetadata(BaseModel):
    """Lightweight Entry representation returned by ``GET /entries``."""

    id: UUID
    created_at: datetime
    edited_at: datetime | None = None
    journal_day: date
    title: str
    mood: Mood
    tags: list[str]
    audio_duration_seconds: float

    @computed_field
    @property
    def valence(self) -> int:
        return self.mood.valence


class EntryDetail(Entry):
    """Full Entry returned by ``GET /entries/{id}`` with derived Journal Day."""

    journal_day: date

    @computed_field
    @property
    def valence(self) -> int:
        return self.mood.valence


class MoodPoint(BaseModel):
    """A single Entry's Mood positioned on the fixed Valence scale over time."""

    entry_id: UUID
    journal_day: date
    created_at: datetime
    title: str
    mood: Mood

    @computed_field
    @property
    def valence(self) -> int:
        return self.mood.valence


class TagCount(BaseModel):
    """Usage frequency of a Tag across active Entries."""

    tag: str
    count: int


class Insights(BaseModel):
    """Aggregated Mood trends, frequent Tags, Streak, and totals for ``GET /insights``."""

    total_entries: int
    total_words: int
    current_streak: int
    current_journal_day: date
    mood_over_time: list[MoodPoint]
    frequent_tags: list[TagCount]
