"""Portable export formatters for saved journal Entries.

All exports operate strictly on saved ``Entry`` records loaded from disk —
never in-memory ``Draft`` objects and never files inside ``.trash``.
"""

from __future__ import annotations

import io
import json
import re
import unicodedata
import zipfile
from dataclasses import dataclass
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
    TEXT = "text"
    PDF = "pdf"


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
    valence_label = _format_valence(entry.mood.valence)
    tags_line = ", ".join(entry.tags)

    sections = [
        f"# {entry.title}",
        f"**Journal Day:** {day.isoformat()} · **Mood:** {entry.mood.value} ({valence_label}) · **Tags:** {tags_line}",
    ]

    if entry.prompt:
        sections.append(f"## Prompt\n\n{entry.prompt}")

    sections.append(f"## Summary\n\n{entry.summary}")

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


def _format_valence(valence: int) -> str:
    return f"+{valence}" if valence > 0 else str(valence)


def render_entry_text(entry: Entry, *, day_boundary_hour: int = 4) -> str:
    """Render a single saved Entry as standalone plain text."""

    day = journal_day_for(entry.created_at, day_boundary_hour)
    valence_label = _format_valence(entry.mood.valence)
    meta_lines = [
        f"Journal Day: {day.isoformat()}",
        f"Created: {_format_utc(entry.created_at)}",
    ]
    if entry.edited_at is not None:
        meta_lines.append(f"Edited: {_format_utc(entry.edited_at)}")
    meta_lines.extend(
        [
            f"Mood: {entry.mood.value} ({valence_label})",
            f"Tags: {', '.join(entry.tags)}",
        ]
    )

    sections = [
        entry.title,
        "\n".join(meta_lines),
    ]
    if entry.prompt:
        sections.append(f"Prompt\n{entry.prompt}")
    sections.append(f"Summary\n{entry.summary}")
    if entry.action_items:
        items_text = "\n".join(f"- {item}" for item in entry.action_items)
        sections.append(f"Action Items\n{items_text}")
    sections.append(f"Transcript\n{entry.raw_transcript}")
    return "\n\n".join(sections) + "\n"


_PDF_PAGE_WIDTH = 612.0
_PDF_PAGE_HEIGHT = 792.0
_PDF_MARGIN = 54.0
_PDF_CONTENT_WIDTH = _PDF_PAGE_WIDTH - 2 * _PDF_MARGIN


@dataclass(frozen=True)
class _PdfStyle:
    font: str
    size: float
    leading: float
    space_after: float = 0.0

    @property
    def bold(self) -> bool:
        return self.font == "F2"


_PDF_TITLE_STYLE = _PdfStyle(font="F2", size=18, leading=23, space_after=6)
_PDF_META_STYLE = _PdfStyle(font="F1", size=9.5, leading=13.5, space_after=4)
_PDF_HEADING_STYLE = _PdfStyle(font="F2", size=12, leading=16, space_after=3)
_PDF_BODY_STYLE = _PdfStyle(font="F1", size=11, leading=15, space_after=12)
_PDF_TRANSCRIPT_STYLE = _PdfStyle(font="F1", size=11, leading=15, space_after=0)


def _encode_winansi(text: str) -> bytes:
    """Encode text to Windows-1252 (WinAnsiEncoding) without raising on exotic glyphs."""

    out = bytearray()
    for ch in text:
        try:
            out.extend(ch.encode("cp1252"))
        except UnicodeEncodeError:
            decomposed = unicodedata.normalize("NFKD", ch).encode("cp1252", "ignore")
            out.extend(decomposed if decomposed else b"?")
    return bytes(out)


def _pdf_literal(text: str) -> str:
    """Escape a string as a 7-bit-clean PDF literal string."""

    encoded = _encode_winansi(text)
    parts: list[str] = ["("]
    for byte in encoded:
        if byte == ord("\\"):
            parts.append("\\\\")
        elif byte == ord("("):
            parts.append("\\(")
        elif byte == ord(")"):
            parts.append("\\)")
        elif 0x20 <= byte < 0x7F:
            parts.append(chr(byte))
        else:
            parts.append(f"\\{byte:03o}")
    parts.append(")")
    return "".join(parts)


def _estimate_helvetica_width(text: str, *, size: float, bold: bool = False) -> float:
    """Estimate Helvetica text width in points conservatively so lines stay within margins."""

    scale = 1.07 if bold else 1.0
    total = 0.0
    for ch in text:
        if ch in " ilI1.,;:'!|jtfr()[]":
            factor = 0.34
        elif ch in "MWmw@#%&—":
            factor = 0.88
        elif ch.isupper():
            factor = 0.72
        else:
            factor = 0.56
        total += size * factor * scale
    return total


def _wrap_pdf_paragraph(
    text: str,
    style: _PdfStyle,
    *,
    initial_indent: str = "",
    subsequent_indent: str = "",
) -> list[str]:
    lines: list[str] = []
    for raw_line in text.replace("\r\n", "\n").split("\n"):
        if not raw_line.strip():
            lines.append("")
            continue
        words = raw_line.split()
        current = initial_indent
        for word in words:
            prefix = "" if current in ("", initial_indent, subsequent_indent) else " "
            candidate = f"{current}{prefix}{word}"
            if _estimate_helvetica_width(candidate, size=style.size, bold=style.bold) <= _PDF_CONTENT_WIDTH:
                current = candidate
                continue
            if current.strip():
                lines.append(current)
                current = f"{subsequent_indent}{word}"
            else:
                current = candidate
            while _estimate_helvetica_width(current, size=style.size, bold=style.bold) > _PDF_CONTENT_WIDTH and len(current) > len(subsequent_indent) + 1:
                cut = len(current) - 1
                while cut > len(subsequent_indent) + 1 and _estimate_helvetica_width(current[:cut], size=style.size, bold=style.bold) > _PDF_CONTENT_WIDTH:
                    cut -= 1
                lines.append(current[:cut])
                current = f"{subsequent_indent}{current[cut:]}"
        if current.strip():
            lines.append(current)
    return lines


def _build_pdf_document(page_streams: list[bytes]) -> bytes:
    """Assemble a minimal, spec-compliant PDF 1.4 document from page content streams."""

    objects: dict[int, bytes] = {
        3: b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
        4: b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica-Bold /Encoding /WinAnsiEncoding >>",
    }
    kid_refs: list[str] = []
    for idx, stream in enumerate(page_streams):
        page_obj_num = 5 + 2 * idx
        content_obj_num = 6 + 2 * idx
        kid_refs.append(f"{page_obj_num} 0 R")
        objects[page_obj_num] = (
            f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {int(_PDF_PAGE_WIDTH)} {int(_PDF_PAGE_HEIGHT)}] "
            f"/Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {content_obj_num} 0 R >>"
        ).encode("ascii")
        objects[content_obj_num] = (
            f"<< /Length {len(stream)} >>\nstream\n".encode("ascii") + stream + b"\nendstream"
        )

    objects[1] = b"<< /Type /Catalog /Pages 2 0 R >>"
    objects[2] = f"<< /Type /Pages /Kids [{' '.join(kid_refs)}] /Count {len(kid_refs)} >>".encode(
        "ascii"
    )

    total_objects = len(objects) + 1
    output = bytearray(b"%PDF-1.4\n")
    offsets: dict[int, int] = {}
    for obj_num in range(1, total_objects):
        offsets[obj_num] = len(output)
        output.extend(f"{obj_num} 0 obj\n".encode("ascii"))
        output.extend(objects[obj_num])
        output.extend(b"\nendobj\n")

    xref_offset = len(output)
    output.extend(f"xref\n0 {total_objects}\n".encode("ascii"))
    output.extend(b"0000000000 65535 f \n")
    for obj_num in range(1, total_objects):
        output.extend(f"{offsets[obj_num]:010d} 00000 n \n".encode("ascii"))

    output.extend(
        (
            f"trailer\n<< /Size {total_objects} /Root 1 0 R >>\n"
            f"startxref\n{xref_offset}\n%%EOF\n"
        ).encode("ascii")
    )
    return bytes(output)


def render_entry_pdf(entry: Entry, *, day_boundary_hour: int = 4) -> bytes:
    """Render a single saved Entry as a readable, multi-page PDF 1.4 document."""

    day = journal_day_for(entry.created_at, day_boundary_hour)
    valence_label = _format_valence(entry.mood.valence)

    pages: list[list[str]] = [[]]
    y = _PDF_PAGE_HEIGHT - _PDF_MARGIN

    def _new_page() -> None:
        nonlocal y
        pages.append([])
        y = _PDF_PAGE_HEIGHT - _PDF_MARGIN

    def _write_lines(lines: list[str], style: _PdfStyle) -> None:
        nonlocal y
        for line in lines:
            if not line:
                y -= style.leading * 0.55
                if y < _PDF_MARGIN:
                    _new_page()
                continue
            if y - style.leading < _PDF_MARGIN:
                _new_page()
            y -= style.leading
            pages[-1].append(
                f"BT /{style.font} {style.size:g} Tf {_PDF_MARGIN:g} {y:.2f} Td {_pdf_literal(line)} Tj ET"
            )
        y -= style.space_after

    def _write_rule() -> None:
        nonlocal y
        if y - 14 < _PDF_MARGIN:
            _new_page()
        y -= 6
        pages[-1].append(
            f"0.8 0.8 0.8 RG 0.75 w {_PDF_MARGIN:g} {y:.2f} m "
            f"{_PDF_PAGE_WIDTH - _PDF_MARGIN:g} {y:.2f} l S 0 0 0 RG"
        )
        y -= 14

    _write_lines(_wrap_pdf_paragraph(entry.title, _PDF_TITLE_STYLE), _PDF_TITLE_STYLE)

    meta_lines = [
        f"Journal Day: {day.isoformat()}  |  Created: {_format_utc(entry.created_at)}",
        f"Mood: {entry.mood.value} ({valence_label})  |  Tags: {', '.join(entry.tags)}",
    ]
    if entry.edited_at is not None:
        meta_lines.insert(1, f"Edited: {_format_utc(entry.edited_at)}")

    wrapped_meta: list[str] = []
    for meta_line in meta_lines:
        wrapped_meta.extend(_wrap_pdf_paragraph(meta_line, _PDF_META_STYLE))
    _write_lines(wrapped_meta, _PDF_META_STYLE)
    _write_rule()

    if entry.prompt:
        _write_lines(["Prompt"], _PDF_HEADING_STYLE)
        _write_lines(_wrap_pdf_paragraph(entry.prompt, _PDF_BODY_STYLE), _PDF_BODY_STYLE)

    _write_lines(["Summary"], _PDF_HEADING_STYLE)
    _write_lines(_wrap_pdf_paragraph(entry.summary, _PDF_BODY_STYLE), _PDF_BODY_STYLE)

    if entry.action_items:
        _write_lines(["Action Items"], _PDF_HEADING_STYLE)
        item_lines: list[str] = []
        for item in entry.action_items:
            item_lines.extend(
                _wrap_pdf_paragraph(
                    item,
                    _PDF_BODY_STYLE,
                    initial_indent="- ",
                    subsequent_indent="  ",
                )
            )
        _write_lines(item_lines, _PDF_BODY_STYLE)

    _write_lines(["Transcript"], _PDF_HEADING_STYLE)
    _write_lines(_wrap_pdf_paragraph(entry.raw_transcript, _PDF_TRANSCRIPT_STYLE), _PDF_TRANSCRIPT_STYLE)

    streams = ["\n".join(commands).encode("ascii") for commands in pages]
    return _build_pdf_document(streams)
