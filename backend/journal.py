"""Persistence for individual JSON journal Entries."""

from __future__ import annotations

import re
from pathlib import Path

from backend.models import Entry


def initialize_journal_directories(journals_dir: Path) -> None:
    """Create the journal and recoverable-trash directories if needed."""

    journals_dir.mkdir(parents=True, exist_ok=True)
    (journals_dir / ".trash").mkdir(exist_ok=True)


def save_entry(entry: Entry, journals_dir: Path) -> Entry:
    """Persist an Entry as a readable, uniquely named JSON file."""

    initialize_journal_directories(journals_dir)
    slug = re.sub(r"[^a-z0-9]+", "-", entry.title.lower()).strip("-") or "entry"
    filename = f"{entry.created_at:%Y-%m-%d}_{slug}_{str(entry.id)[:8]}.json"
    path = journals_dir / filename
    with path.open("x", encoding="utf-8", newline="\n") as file:
        file.write(entry.model_dump_json(indent=2))
        file.write("\n")
    return entry
