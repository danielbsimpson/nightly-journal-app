"""Persistence and Journal Day helpers for individual JSON journal Entries."""

from __future__ import annotations

import logging
import re
from datetime import date, datetime, timedelta
from pathlib import Path
from uuid import UUID

from pydantic import ValidationError

from backend.models import Entry

logger = logging.getLogger(__name__)


def initialize_journal_directories(journals_dir: Path) -> None:
    """Create the journal and recoverable-trash directories if needed."""

    journals_dir.mkdir(parents=True, exist_ok=True)
    (journals_dir / ".trash").mkdir(exist_ok=True)


def journal_day_for(created_at: datetime, day_boundary_hour: int = 4) -> date:
    """Derive the Journal Day for a UTC timestamp in local time (ADR 0002)."""

    local_dt = created_at.astimezone()
    if local_dt.hour < day_boundary_hour:
        return local_dt.date() - timedelta(days=1)
    return local_dt.date()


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


def _read_entry_file(path: Path) -> Entry | None:
    if not path.is_file():
        return None
    try:
        return Entry.model_validate_json(path.read_text(encoding="utf-8"))
    except (OSError, ValidationError):
        logger.warning("Skipping unreadable or invalid Entry file: %s", path)
        return None


def load_all_entries(journals_dir: Path) -> list[Entry]:
    """Load every valid Entry JSON file from ``journals_dir`` (ignoring ``.trash``)."""

    if not journals_dir.is_dir():
        return []

    entries: list[Entry] = []
    for path in sorted(journals_dir.glob("*.json")):
        entry = _read_entry_file(path)
        if entry is not None:
            entries.append(entry)
    return entries


def load_entry(entry_id: UUID, journals_dir: Path) -> Entry | None:
    """Resolve an Entry by UUID via directory glob on its 8-char suffix (ADR 0001)."""

    if not journals_dir.is_dir():
        return None

    prefix = str(entry_id)[:8]
    checked: set[Path] = set()
    for path in sorted(journals_dir.glob(f"*_{prefix}.json")):
        checked.add(path)
        entry = _read_entry_file(path)
        if entry is not None and entry.id == entry_id:
            return entry

    for path in sorted(journals_dir.glob("*.json")):
        if path in checked:
            continue
        entry = _read_entry_file(path)
        if entry is not None and entry.id == entry_id:
            return entry
    return None
