"""Persistence and Journal Day helpers for individual JSON journal Entries."""

from __future__ import annotations

import logging
import os
import re
import shutil
import tempfile
from datetime import date, datetime, timedelta, timezone
from pathlib import Path
from uuid import UUID

from pydantic import ValidationError

from backend.models import Entry, EntryUpdate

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


def slugify_title(title: str) -> str:
    """Turn an Entry title into a readable lowercase filename slug."""

    return re.sub(r"[^a-z0-9]+", "-", title.lower()).strip("-") or "entry"


def save_entry(entry: Entry, journals_dir: Path) -> Entry:
    """Persist an Entry as a readable, uniquely named JSON file."""

    initialize_journal_directories(journals_dir)
    slug = slugify_title(entry.title)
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


def _locate_entry(entry_id: UUID, journals_dir: Path) -> tuple[Path, Entry] | None:
    if not journals_dir.is_dir():
        return None

    prefix = str(entry_id)[:8]
    checked: set[Path] = set()
    for path in sorted(journals_dir.glob(f"*_{prefix}.json")):
        checked.add(path)
        entry = _read_entry_file(path)
        if entry is not None and entry.id == entry_id:
            return path, entry

    for path in sorted(journals_dir.glob("*.json")):
        if path in checked:
            continue
        entry = _read_entry_file(path)
        if entry is not None and entry.id == entry_id:
            return path, entry
    return None


def load_entry(entry_id: UUID, journals_dir: Path) -> Entry | None:
    """Resolve an Entry by UUID via directory glob on its 8-char suffix (ADR 0001)."""

    found = _locate_entry(entry_id, journals_dir)
    return found[1] if found is not None else None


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


def delete_entry(entry_id: UUID, journals_dir: Path) -> Path | None:
    """Move an Entry's JSON file into ``journals_dir/.trash`` without unlinking it."""

    found = _locate_entry(entry_id, journals_dir)
    if found is None:
        return None

    source_path, _ = found
    initialize_journal_directories(journals_dir)
    destination = _unique_trash_destination(journals_dir / ".trash", source_path.name)
    shutil.move(str(source_path), str(destination))
    return destination


def _write_entry_atomically(path: Path, entry: Entry) -> None:
    descriptor, tmp_name = tempfile.mkstemp(
        dir=path.parent,
        prefix=f".{path.stem}.",
        suffix=".tmp",
    )
    tmp_path = Path(tmp_name)
    try:
        with os.fdopen(descriptor, "w", encoding="utf-8", newline="\n") as file:
            file.write(entry.model_dump_json(indent=2))
            file.write("\n")
        os.replace(tmp_path, path)
    except BaseException:
        tmp_path.unlink(missing_ok=True)
        raise


def update_entry(
    entry_id: UUID,
    updates: EntryUpdate,
    journals_dir: Path,
) -> Entry | None:
    """Apply editable field updates to an Entry in place without renaming its file."""

    found = _locate_entry(entry_id, journals_dir)
    if found is None:
        return None

    path, existing = found
    changes = {field: getattr(updates, field) for field in updates.model_fields_set}
    if existing.edited_at is None:
        changes["edited_at"] = datetime.now(timezone.utc)  # noqa: UP017

    updated = Entry.model_validate({**existing.model_dump(), **changes})
    _write_entry_atomically(path, updated)
    return updated
