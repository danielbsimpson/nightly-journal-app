"""Pydantic data models for the Voice Journal backend.

``Mood`` is a closed vocabulary fixed in code — not configurable — so the mood
chart keeps a stable axis across every entry ever written (see README,
"Mood vocabulary"). Each mood carries a valence of −1 / 0 / +1, which orders
the chart; it is not a score of the Author's day.

``Draft`` is what ``/process`` returns: a processed Entry the Author has not
yet committed. It lives only in the browser until saved via ``POST /entries``.
"""

from __future__ import annotations

from datetime import date, datetime, timedelta, timezone
from enum import Enum
from typing import Literal
from uuid import UUID, uuid4

from pydantic import (
    BaseModel,
    ConfigDict,
    Field,
    computed_field,
    field_validator,
    model_validator,
)

from backend.config import MAX_RECORDING_SECONDS

MAX_TITLE_CHARS = 300
MAX_SUMMARY_CHARS = 20_000
MAX_TRANSCRIPT_CHARS = 100_000
MAX_PROMPT_CHARS = 500
MAX_TAG_CHARS = 64
MAX_ACTION_ITEMS = 50
MAX_ACTION_ITEM_CHARS = 500
MAX_EXISTING_TAGS = 200
MAX_QUERY_CHARS = 200
MAX_WEEKLY_REVIEW_ITEMS = 8
MAX_WEEKLY_THEME_CHARS = 120
MAX_WEEKLY_NOTE_CHARS = 300
WEEKLY_REVIEW_INTERPRETATION_LABEL = "Model interpretation"


def normalize_tags(tags: list[str]) -> list[str]:
    """Strip, lowercase, and validate a list of Tags."""

    cleaned: list[str] = []
    for tag in tags:
        stripped = tag.strip().lower()
        if not stripped:
            raise ValueError("tags must not be blank")
        if len(stripped) > MAX_TAG_CHARS:
            raise ValueError(f"each tag must be at most {MAX_TAG_CHARS} characters")
        cleaned.append(stripped)
    return cleaned


def validate_action_items(items: list[str]) -> list[str]:
    """Strip and validate a list of Action Items."""

    cleaned: list[str] = []
    for item in items:
        stripped = item.strip()
        if not stripped:
            raise ValueError("action items must not be blank")
        if len(stripped) > MAX_ACTION_ITEM_CHARS:
            raise ValueError(
                f"each action item must be at most {MAX_ACTION_ITEM_CHARS} characters"
            )
        cleaned.append(stripped)
    return cleaned


def validate_optional_prompt(value: str | None) -> str | None:
    """Strip and validate an optional Prompt shown to the Author before recording."""

    if value is None:
        return None
    stripped = value.strip()
    if not stripped:
        raise ValueError("prompt must not be blank")
    if len(stripped) > MAX_PROMPT_CHARS:
        raise ValueError(f"prompt must be at most {MAX_PROMPT_CHARS} characters")
    return stripped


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

    title: str = Field(min_length=1, max_length=MAX_TITLE_CHARS)
    summary: str = Field(min_length=1, max_length=MAX_SUMMARY_CHARS)
    mood: Mood
    tags: list[str] = Field(min_length=3, max_length=5)
    action_items: list[str] = Field(default_factory=list, max_length=MAX_ACTION_ITEMS)

    @field_validator("title", "summary")
    @classmethod
    def _must_not_be_blank(cls, value: str) -> str:
        if not value.strip():
            raise ValueError("must not be blank")
        return value

    @field_validator("tags")
    @classmethod
    def _normalize_tags(cls, tags: list[str]) -> list[str]:
        return normalize_tags(tags)

    @field_validator("action_items")
    @classmethod
    def _validate_action_items(cls, items: list[str]) -> list[str]:
        return validate_action_items(items)


class EntryCreate(Draft):
    """A reviewed Draft submitted for durable storage."""

    model_config = ConfigDict(extra="forbid")

    raw_transcript: str = Field(min_length=1, max_length=MAX_TRANSCRIPT_CHARS)
    audio_duration_seconds: float = Field(
        gt=0,
        le=MAX_RECORDING_SECONDS,
        allow_inf_nan=False,
    )
    prompt: str | None = Field(default=None, max_length=MAX_PROMPT_CHARS)

    @field_validator("raw_transcript")
    @classmethod
    def _transcript_must_not_be_blank(cls, value: str) -> str:
        if not value.strip():
            raise ValueError("must not be blank")
        return value

    @field_validator("prompt")
    @classmethod
    def _validate_prompt(cls, value: str | None) -> str | None:
        return validate_optional_prompt(value)


class Entry(EntryCreate):
    """A saved Entry with server-generated identity and timestamps."""

    model_config = ConfigDict(extra="ignore")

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

    title: str | None = Field(default=None, min_length=1, max_length=MAX_TITLE_CHARS)
    summary: str | None = Field(default=None, min_length=1, max_length=MAX_SUMMARY_CHARS)
    mood: Mood | None = None
    tags: list[str] | None = Field(default=None, min_length=3, max_length=5)
    action_items: list[str] | None = Field(default=None, max_length=MAX_ACTION_ITEMS)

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
        return normalize_tags(tags)

    @field_validator("action_items")
    @classmethod
    def _validate_action_items(cls, items: list[str] | None) -> list[str] | None:
        if items is None:
            return None
        return validate_action_items(items)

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


def _validate_non_blank_strings(
    items: list[str],
    *,
    field_label: str,
    max_chars: int,
) -> list[str]:
    cleaned: list[str] = []
    for item in items:
        stripped = item.strip()
        if not stripped:
            raise ValueError(f"{field_label} must not be blank")
        if len(stripped) > max_chars:
            raise ValueError(f"each {field_label} item must be at most {max_chars} characters")
        cleaned.append(stripped)
    return cleaned


class WeeklyReviewDraft(BaseModel):
    """Model-generated Weekly Review payload before persistence metadata is added."""

    title: str = Field(min_length=1, max_length=MAX_TITLE_CHARS)
    overview: str = Field(min_length=1, max_length=MAX_SUMMARY_CHARS)
    themes: list[str] = Field(min_length=1, max_length=MAX_WEEKLY_REVIEW_ITEMS)
    highlights: list[str] = Field(default_factory=list, max_length=MAX_WEEKLY_REVIEW_ITEMS)
    open_threads: list[str] = Field(default_factory=list, max_length=MAX_WEEKLY_REVIEW_ITEMS)

    @field_validator("title", "overview")
    @classmethod
    def _strip_and_require_non_blank(cls, value: str) -> str:
        stripped = value.strip()
        if not stripped:
            raise ValueError("must not be blank")
        return stripped

    @field_validator("themes")
    @classmethod
    def _validate_themes(cls, items: list[str]) -> list[str]:
        return _validate_non_blank_strings(
            items,
            field_label="themes",
            max_chars=MAX_WEEKLY_THEME_CHARS,
        )

    @field_validator("highlights")
    @classmethod
    def _validate_highlights(cls, items: list[str]) -> list[str]:
        return _validate_non_blank_strings(
            items,
            field_label="highlights",
            max_chars=MAX_WEEKLY_NOTE_CHARS,
        )

    @field_validator("open_threads")
    @classmethod
    def _validate_open_threads(cls, items: list[str]) -> list[str]:
        return _validate_non_blank_strings(
            items,
            field_label="open_threads",
            max_chars=MAX_WEEKLY_NOTE_CHARS,
        )


class WeeklyReview(WeeklyReviewDraft):
    """A stored model interpretation spanning one Monday–Sunday Journal Day week.

    Stored separately from Entries and never counted toward a Streak.
    """

    model_config = ConfigDict(extra="ignore")

    id: UUID = Field(default_factory=uuid4)
    week_start: date
    week_end: date
    generated_at: datetime = Field(
        default_factory=lambda: datetime.now(timezone.utc)  # noqa: UP017
    )
    is_model_interpretation: Literal[True] = True
    interpretation_label: str = WEEKLY_REVIEW_INTERPRETATION_LABEL
    source_entry_ids: list[UUID] = Field(min_length=1)
    source_entry_count: int = Field(ge=1)
    source_fingerprint: str = Field(min_length=1)
    outdated: bool = False
    outdated_at: datetime | None = None

    @model_validator(mode="after")
    def _validate_monday_to_sunday_week(self) -> WeeklyReview:
        if self.week_start.weekday() != 0:
            raise ValueError("week_start must be a Monday")
        if self.week_end != self.week_start + timedelta(days=6):
            raise ValueError("week_end must be the Sunday 6 days after week_start")
        if self.source_entry_count != len(self.source_entry_ids):
            raise ValueError("source_entry_count must match source_entry_ids length")
        if not self.interpretation_label.strip():
            self.interpretation_label = WEEKLY_REVIEW_INTERPRETATION_LABEL
        return self
