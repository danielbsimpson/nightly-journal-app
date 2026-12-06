"""Portable export formatters for saved journal Entries.

All exports operate strictly on saved ``Entry`` records loaded from disk —
never in-memory ``Draft`` objects and never files inside ``.trash``.
"""

from __future__ import annotations

import io
import json
import re
import zipfile
from datetime import datetime, timezone
from enum import Enum

from backend.journal import journal_day_for, slugify_title
from backend.models import Entry, EntryDetail

EXPORT_SCHEMA_VERSION = 1


class ExportFormat(str, Enum):
    """Supported download formats for ``GET /export``."""

    JSON = "json"
    MARKDOWN = "markdown"
    ZIP = "zip"


class SingleEntryExportFormat(str, Enum):
    """Supported download formats for ``GET /entries/{id}/export``."""

    MARKDOWN = "markdown"
    JSON = "json"


def entry_export_filename(entry: Entry, *, day_boundary_hour: int = 4, extension: str = "md") -> str:
    """Build a readable, unique export filename using Journal Day and 8-char UUID."""

    day = journal_day_for(entry.created_at, day_boundary_hour)
    slug = slugify_title(entry.title)
    return f"{day:%Y-%m-%d}_{slug}_{str(entry.id)[:8]}.{extension}"


def _sorted_entries(entries: list[Entry]) -> list[Entry]:
    return sorted(entries, key=lambda entry: (entry.created_at, str(entry.id)))


def _entry_detail_dict(entry: Entry, day_boundary_hour: int) -> dict:
    detail = EntryDetail(
        **entry.model_dump(),
        journal_day=journal_day_for(entry.created_at, day_boundary_hour),
    )
    return detail.model_dump(mode="json")


def render_json_export(
    entries: list[Entry],
    *,
    day_boundary_hour: int = 4,
    exported_at: datetime | None = None,
) -> bytes:
    """Serialize saved Entries into the documented portable JSON backup."""

    ordered = _sorted_entries(entries)
    timestamp = exported_at or datetime.now(timezone.utc)  # noqa: UP017
    payload = {
        "schema_version": EXPORT_SCHEMA_VERSION,
        "exported_at": _format_utc(timestamp),
        "entry_count": len(ordered),
        "entries": [_entry_detail_dict(entry, day_boundary_hour) for entry in ordered],
    }
    return (json.dumps(payload, indent=2) + "\n").encode("utf-8")


def _format_utc(value: datetime) -> str:
    return value.astimezone(timezone.utc).isoformat().replace("+00:00", "Z")  # noqa: UP017


def _yaml_scalar(value: str) -> str:
    if re.fullmatch(r"[A-Za-z0-9._-]+", value):
        return value
    return json.dumps(value)


def _render_entry_markdown_body(entry: Entry, *, day_boundary_hour: int = 4) -> str:
    day = journal_day_for(entry.created_at, day_boundary_hour)
    valence = entry.mood.valence
    valence_label = f"+{valence}" if valence > 0 else str(valence)
    tags_line = ", ".join(entry.tags)

    sections = [
        f"# {entry.title}",
        f"**Journal Day:** {day.isoformat()} · **Mood:** {entry.mood.value} ({valence_label}) · **Tags:** {tags_line}",
        f"## Summary\n\n{entry.summary}",
    ]

    if entry.action_items:
        items_md = "\n".join(f"- {item}" for item in entry.action_items)
        sections.append(f"## Action Items\n\n{items_md}")

    sections.append(f"## Transcript\n\n{entry.raw_transcript}")
    return "\n\n".join(sections)


def render_entry_markdown(entry: Entry, *, day_boundary_hour: int = 4) -> str:
    """Render a single saved Entry as standalone Markdown with YAML frontmatter."""

    day = journal_day_for(entry.created_at, day_boundary_hour)
    valence = entry.mood.valence

    frontmatter = "\n".join(
        [
            "---",
            f"id: {entry.id}",
            f"journal_day: {day.isoformat()}",
            f"created_at: {_format_utc(entry.created_at)}",
            f"edited_at: {_format_utc(entry.edited_at) if entry.edited_at is not None else 'null'}",
            f"mood: {entry.mood.value}",
            f"valence: {valence}",
            "tags:",
            *(f"  - {_yaml_scalar(tag)}" for tag in entry.tags),
            f"audio_duration_seconds: {entry.audio_duration_seconds}",
            "---",
        ]
    )

    body = _render_entry_markdown_body(entry, day_boundary_hour=day_boundary_hour)
    return f"{frontmatter}\n\n{body}\n"


def render_markdown_export(entries: list[Entry], *, day_boundary_hour: int = 4) -> bytes:
    """Render all saved Entries into a single readable Markdown document."""

    ordered = _sorted_entries(entries)
    if not ordered:
        return b"# Voice Journal Export\n\nNo saved Entries.\n"

    rendered = [
        _render_entry_markdown_body(entry, day_boundary_hour=day_boundary_hour)
        for entry in ordered
    ]
    return ("\n\n---\n\n".join(rendered) + "\n").encode("utf-8")


def render_markdown_zip_export(entries: list[Entry], *, day_boundary_hour: int = 4) -> bytes:
    """Bundle saved Entries as individual Markdown files inside a ZIP archive."""

    ordered = _sorted_entries(entries)
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, mode="w", compression=zipfile.ZIP_DEFLATED) as archive:
        for entry in ordered:
            filename = entry_export_filename(
                entry,
                day_boundary_hour=day_boundary_hour,
                extension="md",
            )
            markdown = render_entry_markdown(entry, day_boundary_hour=day_boundary_hour)
            archive.writestr(filename, markdown.encode("utf-8"))
    return buffer.getvalue()
