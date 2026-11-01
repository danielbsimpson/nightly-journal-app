"""Tests for the Draft schema and the closed Mood vocabulary.

The mood table is fixed in code by design (see README "Mood vocabulary"):
a per-installation vocabulary would leave the mood chart with no stable axis.
The expected values below are copied from that table, not derived from the code.
"""

from __future__ import annotations

import pytest
from pydantic import ValidationError

from backend.models import Draft, Mood

# From the README "Mood vocabulary" table.
MOOD_VALENCE_TABLE = {
    "grateful": 1,
    "excited": 1,
    "hopeful": 1,
    "reflective": 0,
    "neutral": 0,
    "anxious": -1,
    "frustrated": -1,
    "sad": -1,
}


def test_mood_vocabulary_matches_the_readme_table():
    assert {mood.value for mood in Mood} == set(MOOD_VALENCE_TABLE)


@pytest.mark.parametrize("name, valence", MOOD_VALENCE_TABLE.items())
def test_each_mood_carries_its_documented_valence(name: str, valence: int):
    assert Mood(name).valence == valence


# The worked example from the README's /process documentation.
README_DRAFT = {
    "title": "A Tough Day Redeemed by an Evening Run",
    "summary": (
        "Work felt overwhelming with self-doubt around project decisions. "
        "An evening run helped reset mentally. A reminder to protect morning "
        "focus time was noted."
    ),
    "mood": "reflective",
    "tags": ["work", "mental health", "exercise", "productivity"],
    "action_items": ["Block focus time tomorrow morning"],
}


def test_draft_accepts_the_readme_worked_example():
    draft = Draft.model_validate(README_DRAFT)
    assert draft.title == README_DRAFT["title"]
    assert draft.mood is Mood.REFLECTIVE
    assert draft.tags == README_DRAFT["tags"]
    assert draft.action_items == README_DRAFT["action_items"]


def test_draft_rejects_a_mood_outside_the_closed_set():
    with pytest.raises(ValidationError):
        Draft.model_validate({**README_DRAFT, "mood": "melancholy"})


def test_draft_may_have_no_action_items():
    draft = Draft.model_validate({**README_DRAFT, "action_items": []})
    assert draft.action_items == []


def test_draft_lowercases_tags():
    draft = Draft.model_validate(
        {**README_DRAFT, "tags": ["Work", "Mental Health", "Running"]}
    )
    assert draft.tags == ["work", "mental health", "running"]


@pytest.mark.parametrize(
    "tags",
    [
        ["work", "health"],  # too few
        ["a", "b", "c", "d", "e", "f"],  # too many
    ],
)
def test_draft_requires_three_to_five_tags(tags: list[str]):
    with pytest.raises(ValidationError):
        Draft.model_validate({**README_DRAFT, "tags": tags})


@pytest.mark.parametrize("field", ["title", "summary"])
def test_draft_rejects_blank_text_fields(field: str):
    with pytest.raises(ValidationError):
        Draft.model_validate({**README_DRAFT, field: "   "})
