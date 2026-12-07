"""Browser-level acceptance tests for browsing Entries by Journal Day.

Starts the real FastAPI app on a free localhost port with fake service
dependencies and an isolated temporary journal directory, then drives headless
Chrome/Edge over Chrome DevTools Protocol (CDP) to verify Author-facing list,
Journal Day grouping, detail view, collapsible Transcript, and responsive
desktop/tablet layouts.
"""

from __future__ import annotations

import asyncio
import io
import json
import shutil
import socket
import subprocess
import tempfile
import threading
import time
import zipfile
from datetime import datetime, timezone
from pathlib import Path
from uuid import uuid4

import httpx
import pytest
import uvicorn
import websockets

from backend import llm, main
from backend.config import Settings
from backend.models import Draft

_UTC = timezone.utc  # noqa: UP017


def _find_browser() -> str | None:
    candidates = [
        shutil.which("chrome"),
        shutil.which("google-chrome"),
        shutil.which("chromium"),
        shutil.which("chromium-browser"),
        shutil.which("msedge"),
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
    ]
    for candidate in candidates:
        if candidate and Path(candidate).is_file():
            return candidate
    return None


def _free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def _write_entry(
    journals_dir: Path,
    *,
    created_at: datetime,
    title: str,
    mood: str,
    tags: list[str],
    summary: str,
    raw_transcript: str,
    action_items: list[str] | None = None,
    edited_at: datetime | None = None,
) -> dict:
    journals_dir.mkdir(parents=True, exist_ok=True)
    entry_id = uuid4()
    payload = {
        "id": str(entry_id),
        "created_at": created_at.astimezone(_UTC).isoformat().replace("+00:00", "Z"),
        "edited_at": (
            edited_at.astimezone(_UTC).isoformat().replace("+00:00", "Z")
            if edited_at is not None
            else None
        ),
        "title": title,
        "summary": summary,
        "mood": mood,
        "tags": tags,
        "action_items": action_items or [],
        "raw_transcript": raw_transcript,
        "audio_duration_seconds": 24.0,
    }
    filename = f"{created_at:%Y-%m-%d}_entry_{str(entry_id)[:8]}.json"
    (journals_dir / filename).write_text(json.dumps(payload, indent=2), encoding="utf-8")
    return payload


class _LiveServer:
    def __init__(self, app) -> None:
        self.port = _free_port()
        self.url = f"http://127.0.0.1:{self.port}"
        config = uvicorn.Config(
            app,
            host="127.0.0.1",
            port=self.port,
            log_level="error",
            lifespan="on",
        )
        self._server = uvicorn.Server(config)
        self._thread = threading.Thread(target=self._server.run, daemon=True)

    def __enter__(self):
        self._thread.start()
        deadline = time.monotonic() + 10.0
        while time.monotonic() < deadline:
            try:
                response = httpx.get(f"{self.url}/health", timeout=0.5)
                if response.status_code == 200:
                    return self
            except httpx.HTTPError:
                time.sleep(0.05)
        raise RuntimeError("Live test server failed to become healthy.")

    def __exit__(self, *args) -> None:
        self._server.should_exit = True
        self._thread.join(timeout=5.0)


class _CDPPage:
    def __init__(self, ws_url: str) -> None:
        self._ws_url = ws_url
        self._ws = None
        self._next_id = 0

    async def __aenter__(self):
        self._ws = await websockets.connect(self._ws_url, max_size=4 * 1024 * 1024)
        await self.send("Page.enable")
        await self.send("Runtime.enable")
        return self

    async def __aexit__(self, *args) -> None:
        if self._ws is not None:
            await self._ws.close()

    async def send(self, method: str, params: dict | None = None) -> dict:
        self._next_id += 1
        request_id = self._next_id
        await self._ws.send(
            json.dumps({"id": request_id, "method": method, "params": params or {}})
        )
        while True:
            raw = await asyncio.wait_for(self._ws.recv(), timeout=10.0)
            message = json.loads(raw)
            if message.get("id") == request_id:
                if "error" in message:
                    raise RuntimeError(f"CDP {method} failed: {message['error']}")
                return message.get("result", {})

    async def evaluate(self, expression: str):
        result = await self.send(
            "Runtime.evaluate",
            {
                "expression": expression,
                "awaitPromise": True,
                "returnByValue": True,
            },
        )
        if "exceptionDetails" in result:
            raise AssertionError(f"JS exception: {result['exceptionDetails']}")
        return result.get("result", {}).get("value")

    async def set_viewport(self, width: int, height: int) -> None:
        await self.send(
            "Emulation.setDeviceMetricsOverride",
            {
                "width": width,
                "height": height,
                "deviceScaleFactor": 1,
                "mobile": False,
            },
        )

    async def wait_for(self, predicate_js: str, timeout: float = 5.0) -> None:
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if await self.evaluate(predicate_js):
                return
            await asyncio.sleep(0.05)
        raise AssertionError(f"Timed out waiting for condition: {predicate_js}")


class _HeadlessBrowser:
    def __init__(self, executable: str) -> None:
        self._executable = executable
        self._port = _free_port()
        self._profile_dir = tempfile.mkdtemp(prefix="journal-browser-test-")
        self._process: subprocess.Popen | None = None

    def __enter__(self) -> str:
        self._process = subprocess.Popen(
            [
                self._executable,
                "--headless=new",
                "--disable-gpu",
                "--no-first-run",
                "--no-default-browser-check",
                f"--remote-debugging-port={self._port}",
                f"--user-data-dir={self._profile_dir}",
                "about:blank",
            ],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        deadline = time.monotonic() + 10.0
        while time.monotonic() < deadline:
            try:
                response = httpx.get(
                    f"http://127.0.0.1:{self._port}/json/list",
                    timeout=0.5,
                )
                targets = response.json()
                for target in targets:
                    if target.get("type") == "page" and target.get("webSocketDebuggerUrl"):
                        return target["webSocketDebuggerUrl"]
            except (httpx.HTTPError, ValueError):
                time.sleep(0.1)
        raise RuntimeError("Headless browser failed to expose a CDP page target.")

    def __exit__(self, *args) -> None:
        if self._process is not None:
            self._process.terminate()
            try:
                self._process.wait(timeout=5.0)
            except subprocess.TimeoutExpired:
                self._process.kill()
        shutil.rmtree(self._profile_dir, ignore_errors=True)


def test_browser_browses_entries_grouped_by_journal_day_and_responsive_layouts(
    monkeypatch, tmp_path
):
    browser_exe = _find_browser()
    if browser_exe is None:
        pytest.skip("No Chrome/Edge browser executable found for browser-level test.")

    journals_dir = tmp_path / "journal"
    _write_entry(
        journals_dir,
        created_at=datetime(2026, 11, 16, 21, 0).astimezone(),
        title="Quiet Monday Evening",
        mood="grateful",
        tags=["gratitude", "family", "rest"],
        summary="A calm end to Monday.",
        raw_transcript="Monday felt steady and peaceful.",
    )
    _write_entry(
        journals_dir,
        created_at=datetime(2026, 11, 17, 22, 0).astimezone(),
        title="Evening Reset",
        mood="reflective",
        tags=["work", "focus", "walking"],
        summary="Unwound after a busy Tuesday.",
        raw_transcript="Tuesday was busy but an evening walk helped.",
    )
    late_entry = _write_entry(
        journals_dir,
        created_at=datetime(2026, 11, 18, 0, 40).astimezone(),
        title="Midnight Walk Reflection",
        mood="hopeful",
        tags=["night", "clarity", "planning"],
        summary="A late-night reflection that belongs to Tuesday's Journal Day.",
        raw_transcript="It is 12:40 AM and I finally feel clear about tomorrow.",
        action_items=["Write the outline first thing"],
    )

    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    monkeypatch.setattr(main, "check_llama_server", lambda *args, **kwargs: False)
    app = main.create_app(
        Settings(journals_dir=str(journals_dir), day_boundary_hour=4)
    )

    async def _run_assertions(ws_url: str, base_url: str) -> None:
        async with _CDPPage(ws_url) as page:
            await page.set_viewport(1280, 800)
            await page.send("Page.navigate", {"url": base_url})
            await page.wait_for(
                "document.querySelectorAll('.entry-list-item').length === 3"
            )

            # 1. Entries are grouped newest-first by Journal Day (00:40 -> 2026-11-17)
            groups = await page.evaluate(
                """(() => Array.from(document.querySelectorAll('.journal-day-group')).map(g => ({
                    day: g.dataset.journalDay,
                    items: Array.from(g.querySelectorAll('.entry-list-item')).map(b => ({
                        id: b.dataset.entryId,
                        title: b.querySelector('.entry-item-title')?.textContent,
                        dayText: b.querySelector('.entry-item-day')?.textContent,
                        mood: b.querySelector('.mood-pill')?.textContent?.trim(),
                        tags: Array.from(b.querySelectorAll('.entry-item-tags li')).map(li => li.textContent),
                    }))
                })))()"""
            )
            assert [g["day"] for g in groups] == ["2026-11-17", "2026-11-16"]
            assert [item["title"] for item in groups[0]["items"]] == [
                "Midnight Walk Reflection",
                "Evening Reset",
            ]
            first_item = groups[0]["items"][0]
            assert first_item["id"] == late_entry["id"]
            assert first_item["dayText"] == "2026-11-17"
            assert first_item["mood"] == "hopeful"
            assert first_item["tags"] == ["night", "clarity", "planning"]

            # 2. Desktop layout: sidebar and main panel sit side-by-side without overflow
            desktop_layout = await page.evaluate(
                """(() => {
                    const sidebar = document.querySelector('.entries-sidebar').getBoundingClientRect();
                    const main = document.querySelector('.journal-main').getBoundingClientRect();
                    return {
                        sidebarRight: sidebar.right,
                        mainLeft: main.left,
                        scrollWidth: document.documentElement.scrollWidth,
                        innerWidth: window.innerWidth,
                    };
                })()"""
            )
            assert desktop_layout["sidebarRight"] <= desktop_layout["mainLeft"]
            assert desktop_layout["scrollWidth"] <= desktop_layout["innerWidth"]

            # 3. Open Entry detail and verify collapsible Transcript
            await page.evaluate(
                f"document.querySelector(\".entry-list-item[data-entry-id='{late_entry['id']}']\").click()"
            )
            await page.wait_for(
                "!document.querySelector('#entry-detail-view').hidden "
                "&& !document.querySelector('#detail-body').hidden"
            )
            detail_before = await page.evaluate(
                """(() => ({
                    recordHidden: document.querySelector('#record-view').hidden,
                    title: document.querySelector('#detail-title').textContent,
                    summary: document.querySelector('#detail-summary').textContent,
                    mood: document.querySelector('#detail-mood').textContent.trim(),
                    tags: Array.from(document.querySelectorAll('#detail-tags li')).map(li => li.textContent),
                    actionItems: Array.from(document.querySelectorAll('#detail-action-items li')).map(li => li.textContent),
                    transcriptOpen: document.querySelector('#detail-transcript-disclosure').open,
                    transcriptText: document.querySelector('#detail-transcript').textContent,
                }))()"""
            )
            assert detail_before["recordHidden"] is True
            assert detail_before["title"] == "Midnight Walk Reflection"
            assert detail_before["summary"] == late_entry["summary"]
            assert detail_before["mood"] == "hopeful"
            assert detail_before["tags"] == ["night", "clarity", "planning"]
            assert detail_before["actionItems"] == ["Write the outline first thing"]
            assert detail_before["transcriptOpen"] is False
            assert detail_before["transcriptText"] == late_entry["raw_transcript"]

            # Expand collapsible Transcript
            await page.evaluate(
                "document.querySelector('#detail-transcript-disclosure summary').click()"
            )
            assert await page.evaluate(
                "document.querySelector('#detail-transcript-disclosure').open"
            ) is True

            # 4. Tablet layout (768x1024): stacked cleanly with no horizontal overflow
            await page.set_viewport(768, 1024)
            await asyncio.sleep(0.1)
            tablet_layout = await page.evaluate(
                """(() => {
                    const sidebar = document.querySelector('.entries-sidebar').getBoundingClientRect();
                    const main = document.querySelector('.journal-main').getBoundingClientRect();
                    return {
                        sidebarBottom: sidebar.bottom,
                        mainTop: main.top,
                        scrollWidth: document.documentElement.scrollWidth,
                        innerWidth: window.innerWidth,
                    };
                })()"""
            )
            assert tablet_layout["sidebarBottom"] <= tablet_layout["mainTop"]
            assert tablet_layout["scrollWidth"] <= tablet_layout["innerWidth"]

            # 5. Navigate back to recording view
            await page.evaluate(
                "document.querySelector('#back-to-record-button').click()"
            )
            assert await page.evaluate(
                "!document.querySelector('#record-view').hidden "
                "&& document.querySelector('#entry-detail-view').hidden"
            ) is True

    with _LiveServer(app) as server, _HeadlessBrowser(browser_exe) as ws_url:
        asyncio.run(_run_assertions(ws_url, server.url))


def test_browser_confirms_and_recoverably_deletes_entry_and_handles_errors(
    monkeypatch, tmp_path
):
    browser_exe = _find_browser()
    if browser_exe is None:
        pytest.skip("No Chrome/Edge browser executable found for browser-level test.")

    journals_dir = tmp_path / "journal"
    kept_entry = _write_entry(
        journals_dir,
        created_at=datetime(2026, 11, 16, 21, 0).astimezone(),
        title="Entry To Keep",
        mood="grateful",
        tags=["gratitude", "family", "rest"],
        summary="A calm reflection to keep.",
        raw_transcript="Keeping this reflection.",
    )
    doomed_entry = _write_entry(
        journals_dir,
        created_at=datetime(2026, 11, 17, 22, 0).astimezone(),
        title="Entry To Delete",
        mood="reflective",
        tags=["work", "cleanup", "evening"],
        summary="A reflection the Author chooses to move to trash.",
        raw_transcript="Moving this reflection to trash.",
    )
    doomed_files = list(journals_dir.glob(f"*_{doomed_entry['id'][:8]}.json"))
    assert len(doomed_files) == 1
    doomed_filename = doomed_files[0].name
    doomed_original_text = doomed_files[0].read_text(encoding="utf-8")

    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    monkeypatch.setattr(main, "check_llama_server", lambda *args, **kwargs: False)
    app = main.create_app(
        Settings(journals_dir=str(journals_dir), day_boundary_hour=4)
    )

    async def _run_assertions(ws_url: str, base_url: str) -> None:
        async with _CDPPage(ws_url) as page:
            await page.set_viewport(1280, 800)
            await page.send("Page.navigate", {"url": base_url})
            await page.wait_for(
                "document.querySelectorAll('.entry-list-item').length === 2"
            )

            # Open the Entry to delete
            await page.evaluate(
                f"document.querySelector(\".entry-list-item[data-entry-id='{doomed_entry['id']}']\").click()"
            )
            await page.wait_for(
                "!document.querySelector('#entry-detail-view').hidden "
                "&& !document.querySelector('#detail-body').hidden"
            )

            # Confirmation panel starts hidden
            assert await page.evaluate(
                "document.querySelector('#delete-confirm-panel').hidden"
            ) is True

            # Clicking Delete opens confirmation without deleting yet
            await page.evaluate(
                "document.querySelector('#delete-entry-button').click()"
            )
            assert await page.evaluate(
                "document.querySelector('#delete-confirm-panel').hidden"
            ) is False
            assert (journals_dir / doomed_filename).is_file()

            # Clicking Cancel dismisses confirmation and keeps the Entry
            await page.evaluate(
                "document.querySelector('#cancel-delete-button').click()"
            )
            assert await page.evaluate(
                "document.querySelector('#delete-confirm-panel').hidden"
            ) is True
            assert await page.evaluate(
                "document.querySelectorAll('.entry-list-item').length"
            ) == 2
            assert (journals_dir / doomed_filename).is_file()

            # Confirm deletion moves file to .trash and updates active list & status
            await page.evaluate(
                "document.querySelector('#delete-entry-button').click()"
            )
            await page.evaluate(
                "document.querySelector('#confirm-delete-button').click()"
            )
            await page.wait_for(
                "document.querySelectorAll('.entry-list-item').length === 1 "
                "&& document.querySelector('#detail-body').hidden"
            )

            result_state = await page.evaluate(
                """(() => ({
                    remainingIds: Array.from(document.querySelectorAll('.entry-list-item')).map(b => b.dataset.entryId),
                    message: document.querySelector('#detail-message').textContent,
                    isError: document.querySelector('#detail-message').dataset.error,
                    confirmHidden: document.querySelector('#delete-confirm-panel').hidden,
                }))()"""
            )
            assert result_state["remainingIds"] == [kept_entry["id"]]
            assert "trash" in result_state["message"].lower()
            assert result_state["isError"] == "false"
            assert result_state["confirmHidden"] is True

            assert not (journals_dir / doomed_filename).exists()
            trashed = journals_dir / ".trash" / doomed_filename
            assert trashed.is_file()
            assert trashed.read_text(encoding="utf-8") == doomed_original_text

            # Error path: open remaining Entry, remove its file on disk, then confirm delete
            await page.evaluate(
                f"document.querySelector(\".entry-list-item[data-entry-id='{kept_entry['id']}']\").click()"
            )
            await page.wait_for(
                "!document.querySelector('#detail-body').hidden "
                "&& document.querySelector('#detail-title').textContent === 'Entry To Keep'"
            )
            for path in journals_dir.glob(f"*_{kept_entry['id'][:8]}.json"):
                path.unlink()

            await page.evaluate(
                "document.querySelector('#delete-entry-button').click()"
            )
            await page.evaluate(
                "document.querySelector('#confirm-delete-button').click()"
            )
            await page.wait_for(
                "document.querySelector('#detail-message').dataset.error === 'true'"
            )
            error_state = await page.evaluate(
                """(() => ({
                    message: document.querySelector('#detail-message').textContent,
                    bodyHidden: document.querySelector('#detail-body').hidden,
                }))()"""
            )
            assert "not be found" in error_state["message"].lower()
            assert error_state["bodyHidden"] is False

    with _LiveServer(app) as server, _HeadlessBrowser(browser_exe) as ws_url:
        asyncio.run(_run_assertions(ws_url, server.url))


def test_browser_edits_entry_details_safely_and_persists_without_renaming(
    monkeypatch, tmp_path
):
    browser_exe = _find_browser()
    if browser_exe is None:
        pytest.skip("No Chrome/Edge browser executable found for browser-level test.")

    journals_dir = tmp_path / "journal"
    entry = _write_entry(
        journals_dir,
        created_at=datetime(2026, 11, 17, 22, 0).astimezone(),
        title="Original Title",
        mood="reflective",
        tags=["work", "focus", "evening"],
        summary="Original summary of the evening.",
        raw_transcript="Exact spoken words that must never change.",
        action_items=["Draft the follow-up note"],
    )
    entry_files = list(journals_dir.glob(f"*_{entry['id'][:8]}.json"))
    assert len(entry_files) == 1
    original_path = entry_files[0]

    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    monkeypatch.setattr(main, "check_llama_server", lambda *args, **kwargs: False)
    app = main.create_app(
        Settings(journals_dir=str(journals_dir), day_boundary_hour=4)
    )

    async def _run_assertions(ws_url: str, base_url: str) -> None:
        async with _CDPPage(ws_url) as page:
            await page.set_viewport(1280, 800)
            await page.send("Page.navigate", {"url": base_url})
            await page.wait_for(
                "document.querySelectorAll('.entry-list-item').length === 1"
            )

            # Open Entry detail
            await page.evaluate(
                f"document.querySelector(\".entry-list-item[data-entry-id='{entry['id']}']\").click()"
            )
            await page.wait_for(
                "!document.querySelector('#detail-body').hidden "
                "&& document.querySelector('#detail-title').textContent === 'Original Title'"
            )
            assert await page.evaluate(
                "document.querySelector('#detail-edited').hidden"
            ) is True

            # Open Edit mode, modify, then Cancel -> Entry remains unchanged
            await page.evaluate(
                "document.querySelector('#edit-entry-button').click()"
            )
            assert await page.evaluate(
                "!document.querySelector('#entry-edit-form').hidden "
                "&& document.querySelector('#detail-read-view').hidden"
            ) is True
            await page.evaluate(
                "document.querySelector('#edit-title').value = 'Aborted Title'"
            )
            await page.evaluate(
                "document.querySelector('#cancel-edit-button').click()"
            )
            assert await page.evaluate(
                "document.querySelector('#entry-edit-form').hidden "
                "&& document.querySelector('#detail-title').textContent === 'Original Title'"
            ) is True

            # Open Edit mode and submit invalid tag count -> shows validation error
            await page.evaluate(
                "document.querySelector('#edit-entry-button').click()"
            )
            await page.evaluate(
                "document.querySelector('#edit-tags').value = 'only-one'"
            )
            await page.evaluate(
                "document.querySelector('#save-edit-button').click()"
            )
            await page.wait_for(
                "document.querySelector('#detail-message').dataset.error === 'true'"
            )
            assert await page.evaluate(
                "!document.querySelector('#entry-edit-form').hidden"
            ) is True

            # Fill valid edits for Title, Summary, Mood, Tags, and Action Items and save
            await page.evaluate(
                """(() => {
                    document.querySelector('#edit-title').value = 'Refined Evening Reflection';
                    document.querySelector('#edit-mood').value = 'grateful';
                    document.querySelector('#edit-summary').value = 'A calmer, corrected summary of the evening.';
                    document.querySelector('#edit-tags').value = 'Gratitude, Rest, Clarity';
                    document.querySelector('#edit-action-items').value = 'Protect morning focus\\nCall Alex';
                    document.querySelector('#save-edit-button').click();
                })()"""
            )
            await page.wait_for(
                "document.querySelector('#entry-edit-form').hidden "
                "&& document.querySelector('#detail-title').textContent === 'Refined Evening Reflection'"
            )

            after_first = await page.evaluate(
                """(() => ({
                    title: document.querySelector('#detail-title').textContent,
                    summary: document.querySelector('#detail-summary').textContent,
                    mood: document.querySelector('#detail-mood').textContent.trim(),
                    tags: Array.from(document.querySelectorAll('#detail-tags li')).map(li => li.textContent),
                    actionItems: Array.from(document.querySelectorAll('#detail-action-items li')).map(li => li.textContent),
                    transcript: document.querySelector('#detail-transcript').textContent,
                    editedHidden: document.querySelector('#detail-edited').hidden,
                    editedText: document.querySelector('#detail-edited').textContent,
                    message: document.querySelector('#detail-message').textContent,
                    sidebarTitle: document.querySelector('.entry-item-title')?.textContent,
                    sidebarMood: document.querySelector('.entry-list-item .mood-pill')?.textContent?.trim(),
                    sidebarTags: Array.from(document.querySelectorAll('.entry-item-tags li')).map(li => li.textContent),
                }))()"""
            )
            assert after_first["title"] == "Refined Evening Reflection"
            assert after_first["summary"] == "A calmer, corrected summary of the evening."
            assert after_first["mood"] == "grateful"
            assert after_first["tags"] == ["gratitude", "rest", "clarity"]
            assert after_first["actionItems"] == ["Protect morning focus", "Call Alex"]
            assert after_first["transcript"] == "Exact spoken words that must never change."
            assert after_first["editedHidden"] is False
            assert "edited" in after_first["editedText"].lower()
            assert "saved" in after_first["message"].lower()
            assert after_first["sidebarTitle"] == "Refined Evening Reflection"
            assert after_first["sidebarMood"] == "grateful"
            assert after_first["sidebarTags"] == ["gratitude", "rest", "clarity"]

            # File on disk was updated in place without renaming and has edited_at
            assert list(journals_dir.glob("*.json")) == [original_path]
            disk_after_first = json.loads(original_path.read_text(encoding="utf-8"))
            first_edited_at = disk_after_first["edited_at"]
            assert first_edited_at is not None
            assert disk_after_first["title"] == "Refined Evening Reflection"
            assert disk_after_first["raw_transcript"] == "Exact spoken words that must never change."

            # Perform a second edit and verify first-edit timestamp is preserved
            await page.evaluate(
                "document.querySelector('#edit-entry-button').click()"
            )
            await page.evaluate(
                """(() => {
                    document.querySelector('#edit-summary').value = 'Second corrected summary.';
                    document.querySelector('#edit-action-items').value = '';
                    document.querySelector('#save-edit-button').click();
                })()"""
            )
            await page.wait_for(
                "document.querySelector('#entry-edit-form').hidden "
                "&& document.querySelector('#detail-summary').textContent === 'Second corrected summary.'"
            )
            assert await page.evaluate(
                "document.querySelector('#detail-actions').hidden"
            ) is True

            disk_after_second = json.loads(original_path.read_text(encoding="utf-8"))
            assert disk_after_second["edited_at"] == first_edited_at
            assert disk_after_second["action_items"] == []

            # Server-rejected edit path: remove Entry file on disk, then submit edit -> shows 404 error
            await page.evaluate(
                "document.querySelector('#edit-entry-button').click()"
            )
            original_path.unlink()
            await page.evaluate(
                """(() => {
                    document.querySelector('#edit-title').value = 'Edit After Removal';
                    document.querySelector('#save-edit-button').click();
                })()"""
            )
            await page.wait_for(
                "document.querySelector('#detail-message').dataset.error === 'true'"
            )
            server_error = await page.evaluate(
                """(() => ({
                    message: document.querySelector('#detail-message').textContent,
                    formHidden: document.querySelector('#entry-edit-form').hidden,
                }))()"""
            )
            assert "not be found" in server_error["message"].lower()
            assert server_error["formHidden"] is False

    with _LiveServer(app) as server, _HeadlessBrowser(browser_exe) as ws_url:
        asyncio.run(_run_assertions(ws_url, server.url))


def test_browser_reprocesses_entry_into_unsaved_draft_with_discard_apply_and_errors(
    monkeypatch, tmp_path
):
    browser_exe = _find_browser()
    if browser_exe is None:
        pytest.skip("No Chrome/Edge browser executable found for browser-level test.")

    journals_dir = tmp_path / "journal"
    _write_entry(
        journals_dir,
        created_at=datetime(2026, 11, 16, 21, 0).astimezone(),
        title="Earlier Walk",
        mood="grateful",
        tags=["walking", "clarity", "rest"],
        summary="A brisk evening walk.",
        raw_transcript="Walking outside cleared my head.",
    )
    edited_timestamp = datetime(2026, 11, 17, 23, 15).astimezone()
    entry = _write_entry(
        journals_dir,
        created_at=datetime(2026, 11, 17, 22, 0).astimezone(),
        edited_at=edited_timestamp,
        title="Hand-Edited Title",
        mood="reflective",
        tags=["focus", "clarity", "evening"],
        summary="My carefully hand-edited summary.",
        raw_transcript="Exact immutable spoken words from Tuesday evening.",
        action_items=["Keep my hand-edited action item"],
    )
    entry_files = list(journals_dir.glob(f"*_{entry['id'][:8]}.json"))
    assert len(entry_files) == 1
    original_path = entry_files[0]
    original_disk_text = original_path.read_text(encoding="utf-8")

    first_draft = Draft(
        title="Fresh Draft Title",
        summary="A newly generated summary from the immutable Transcript.",
        mood="hopeful",
        tags=["clarity", "rest", "focus"],
        action_items=["Protect tomorrow morning"],
    )
    applied_draft = Draft(
        title="Applied Draft Title",
        summary="A refined re-processed summary ready to apply.",
        mood="grateful",
        tags=["clarity", "gratitude", "rest"],
        action_items=["Share thanks with Sam"],
    )

    calls: list[dict] = []
    outcomes: list[Draft | Exception] = [
        first_draft,
        llm.LLMUnavailableError("llama-server is down"),
        applied_draft,
        applied_draft,
    ]

    def fake_process_transcript(transcript, settings, *, existing_tags=(), **kwargs):
        calls.append({"transcript": transcript, "existing_tags": list(existing_tags)})
        outcome = outcomes.pop(0)
        if isinstance(outcome, Exception):
            raise outcome
        return outcome

    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    monkeypatch.setattr(main, "check_llama_server", lambda *args, **kwargs: True)
    monkeypatch.setattr(main, "process_transcript", fake_process_transcript)
    app = main.create_app(
        Settings(journals_dir=str(journals_dir), day_boundary_hour=4)
    )

    async def _run_assertions(ws_url: str, base_url: str) -> None:
        async with _CDPPage(ws_url) as page:
            await page.set_viewport(1280, 800)
            await page.send("Page.navigate", {"url": base_url})
            await page.wait_for(
                "document.querySelectorAll('.entry-list-item').length === 2 "
                "&& document.querySelector('#processing-readiness').textContent === 'Ready'"
            )

            # Open the hand-edited Entry
            await page.evaluate(
                f"document.querySelector(\".entry-list-item[data-entry-id='{entry['id']}']\").click()"
            )
            await page.wait_for(
                "!document.querySelector('#detail-body').hidden "
                "&& document.querySelector('#detail-title').textContent === 'Hand-Edited Title'"
            )
            assert await page.evaluate(
                "document.querySelector('#reprocess-entry-button').disabled"
            ) is False

            # 1. Re-process produces a new unsaved Draft without overwriting the saved Entry
            await page.evaluate(
                "document.querySelector('#reprocess-entry-button').click()"
            )
            await page.wait_for(
                "!document.querySelector('#reprocess-draft-panel').hidden "
                "&& document.querySelector('#reprocess-draft-title').textContent === 'Fresh Draft Title'"
            )
            draft_state = await page.evaluate(
                """(() => ({
                    draftTitle: document.querySelector('#reprocess-draft-title').textContent,
                    draftSummary: document.querySelector('#reprocess-draft-summary').textContent,
                    draftMood: document.querySelector('#reprocess-draft-mood').textContent,
                    draftTags: Array.from(document.querySelectorAll('#reprocess-draft-tags li')).map(li => li.textContent),
                    draftActions: Array.from(document.querySelectorAll('#reprocess-draft-action-items li')).map(li => li.textContent),
                    savedTitle: document.querySelector('#detail-title').textContent,
                    savedSummary: document.querySelector('#detail-summary').textContent,
                    message: document.querySelector('#detail-message').textContent,
                }))()"""
            )
            assert draft_state["draftTitle"] == "Fresh Draft Title"
            assert draft_state["draftSummary"] == first_draft.summary
            assert draft_state["draftMood"] == "Mood: hopeful"
            assert draft_state["draftTags"] == ["clarity", "rest", "focus"]
            assert draft_state["draftActions"] == ["Protect tomorrow morning"]
            assert draft_state["savedTitle"] == "Hand-Edited Title"
            assert draft_state["savedSummary"] == "My carefully hand-edited summary."
            assert "not been changed" in draft_state["message"].lower()
            assert original_path.read_text(encoding="utf-8") == original_disk_text
            assert calls[0]["transcript"] == "Exact immutable spoken words from Tuesday evening."
            assert calls[0]["existing_tags"][0] == "clarity"
            assert set(calls[0]["existing_tags"]) == {
                "clarity",
                "evening",
                "focus",
                "rest",
                "walking",
            }

            # 2. Discard the Draft -> panel hides, saved Entry remains untouched
            await page.evaluate(
                "document.querySelector('#discard-reprocess-draft-button').click()"
            )
            discard_state = await page.evaluate(
                """(() => ({
                    panelHidden: document.querySelector('#reprocess-draft-panel').hidden,
                    savedTitle: document.querySelector('#detail-title').textContent,
                    savedSummary: document.querySelector('#detail-summary').textContent,
                    message: document.querySelector('#detail-message').textContent,
                }))()"""
            )
            assert discard_state["panelHidden"] is True
            assert discard_state["savedTitle"] == "Hand-Edited Title"
            assert discard_state["savedSummary"] == "My carefully hand-edited summary."
            assert "discarded" in discard_state["message"].lower()
            assert original_path.read_text(encoding="utf-8") == original_disk_text

            # 3. Processing error -> shows error envelope message, preserves saved Entry
            await page.evaluate(
                "document.querySelector('#reprocess-entry-button').click()"
            )
            await page.wait_for(
                "document.querySelector('#detail-message').dataset.error === 'true'"
            )
            error_state = await page.evaluate(
                """(() => ({
                    message: document.querySelector('#detail-message').textContent,
                    panelHidden: document.querySelector('#reprocess-draft-panel').hidden,
                    savedTitle: document.querySelector('#detail-title').textContent,
                }))()"""
            )
            assert "LLM_UNAVAILABLE" in error_state["message"]
            assert error_state["panelHidden"] is True
            assert error_state["savedTitle"] == "Hand-Edited Title"
            assert original_path.read_text(encoding="utf-8") == original_disk_text

            # 4. Re-process -> Apply to edit form -> Cancel still preserves saved Entry
            await page.evaluate(
                "document.querySelector('#reprocess-entry-button').click()"
            )
            await page.wait_for(
                "!document.querySelector('#reprocess-draft-panel').hidden "
                "&& document.querySelector('#reprocess-draft-title').textContent === 'Applied Draft Title'"
            )
            await page.evaluate(
                "document.querySelector('#apply-reprocess-draft-button').click()"
            )
            prefilled = await page.evaluate(
                """(() => ({
                    panelHidden: document.querySelector('#reprocess-draft-panel').hidden,
                    formHidden: document.querySelector('#entry-edit-form').hidden,
                    title: document.querySelector('#edit-title').value,
                    mood: document.querySelector('#edit-mood').value,
                    summary: document.querySelector('#edit-summary').value,
                    tags: document.querySelector('#edit-tags').value,
                    actionItems: document.querySelector('#edit-action-items').value,
                }))()"""
            )
            assert prefilled["panelHidden"] is True
            assert prefilled["formHidden"] is False
            assert prefilled["title"] == "Applied Draft Title"
            assert prefilled["mood"] == "grateful"
            assert prefilled["summary"] == applied_draft.summary
            assert prefilled["tags"] == "clarity, gratitude, rest"
            assert prefilled["actionItems"] == "Share thanks with Sam"
            assert original_path.read_text(encoding="utf-8") == original_disk_text

            await page.evaluate(
                "document.querySelector('#cancel-edit-button').click()"
            )
            assert await page.evaluate(
                "document.querySelector('#entry-edit-form').hidden "
                "&& document.querySelector('#detail-title').textContent === 'Hand-Edited Title'"
            ) is True
            assert original_path.read_text(encoding="utf-8") == original_disk_text

            # 5. Re-process -> Apply to edit form -> Save changes explicitly updates Entry
            await page.evaluate(
                "document.querySelector('#reprocess-entry-button').click()"
            )
            await page.wait_for(
                "!document.querySelector('#reprocess-draft-panel').hidden "
                "&& document.querySelector('#reprocess-draft-title').textContent === 'Applied Draft Title'"
            )
            await page.evaluate(
                "document.querySelector('#apply-reprocess-draft-button').click()"
            )
            await page.evaluate(
                "document.querySelector('#save-edit-button').click()"
            )
            await page.wait_for(
                "document.querySelector('#entry-edit-form').hidden "
                "&& document.querySelector('#detail-title').textContent === 'Applied Draft Title'"
            )

            assert list(journals_dir.glob(f"*_{entry['id'][:8]}.json")) == [original_path]
            disk_after = json.loads(original_path.read_text(encoding="utf-8"))
            assert disk_after["title"] == "Applied Draft Title"
            assert disk_after["summary"] == applied_draft.summary
            assert disk_after["mood"] == "grateful"
            assert disk_after["tags"] == ["clarity", "gratitude", "rest"]
            assert disk_after["action_items"] == ["Share thanks with Sam"]
            assert disk_after["raw_transcript"] == "Exact immutable spoken words from Tuesday evening."
            assert disk_after["edited_at"] == entry["edited_at"]

    with _LiveServer(app) as server, _HeadlessBrowser(browser_exe) as ws_url:
        asyncio.run(_run_assertions(ws_url, server.url))


def test_browser_searches_entries_and_filters_by_tag(monkeypatch, tmp_path):
    browser_exe = _find_browser()
    if browser_exe is None:
        pytest.skip("No Chrome/Edge browser executable found for browser-level test.")

    journals_dir = tmp_path / "journal"
    _write_entry(
        journals_dir,
        created_at=datetime(2026, 11, 18, 21, 0).astimezone(),
        title="Evening Marathon Prep",
        mood="hopeful",
        tags=["running", "work", "wellbeing"],
        summary="Felt steady during stretching after a long sprint review.",
        raw_transcript="Spoke about shoes and sprint planning.",
    )
    _write_entry(
        journals_dir,
        created_at=datetime(2026, 11, 17, 20, 30).astimezone(),
        title="Quiet Sunday Coffee",
        mood="grateful",
        tags=["running", "rest", "coffee"],
        summary="Planned my autumn marathon training blocks in the park.",
        raw_transcript="Quiet morning at the kitchen table.",
    )
    _write_entry(
        journals_dir,
        created_at=datetime(2026, 11, 16, 19, 15).astimezone(),
        title="Release Checklist",
        mood="reflective",
        tags=["work", "focus", "release"],
        summary="Wrapped up the backend milestones.",
        raw_transcript="Briefly thought about a marathon but stayed at my desk.",
    )

    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    monkeypatch.setattr(main, "check_llama_server", lambda *args, **kwargs: True)
    app = main.create_app(Settings(journals_dir=str(journals_dir), day_boundary_hour=4))

    async def _run_assertions(ws_url: str, base_url: str) -> None:
        async with _CDPPage(ws_url) as page:
            await page.set_viewport(1280, 900)
            await page.send("Page.navigate", {"url": base_url})

            # 1. Initial load: all 3 Entries visible, tag chips populated, clear button hidden
            await page.wait_for(
                "document.querySelectorAll('.entry-list-item').length === 3 "
                "&& document.querySelectorAll('.tag-filter-chip').length >= 6"
            )
            initial = await page.evaluate(
                """(() => ({
                    titles: Array.from(document.querySelectorAll('.entry-item-title'))
                        .map((el) => el.textContent),
                    tags: Array.from(document.querySelectorAll('.tag-filter-chip'))
                        .map((el) => el.dataset.tag),
                    clearHidden: document.querySelector('#filter-actions-row').hidden,
                }))()"""
            )
            assert initial["titles"] == [
                "Evening Marathon Prep",
                "Quiet Sunday Coffee",
                "Release Checklist",
            ]
            assert "running" in initial["tags"]
            assert "work" in initial["tags"]
            assert initial["clearHidden"] is True

            # 2. Search matches Title & Summary (not Transcript-only "Release Checklist")
            await page.evaluate(
                """(() => {
                    const input = document.querySelector('#entries-search');
                    input.value = 'marathon';
                    input.dispatchEvent(new Event('input', { bubbles: true }));
                })()"""
            )
            await page.wait_for(
                "document.querySelectorAll('.entry-list-item').length === 2 "
                "&& document.querySelector('#entries-status').textContent === '2 matching entries'"
            )
            search_state = await page.evaluate(
                """(() => ({
                    titles: Array.from(document.querySelectorAll('.entry-item-title'))
                        .map((el) => el.textContent),
                    clearHidden: document.querySelector('#filter-actions-row').hidden,
                }))()"""
            )
            assert search_state["titles"] == [
                "Evening Marathon Prep",
                "Quiet Sunday Coffee",
            ]
            assert search_state["clearHidden"] is False

            # 3. Combine search with Tag filter ("work") -> narrows to 1 Entry
            await page.evaluate(
                """document.querySelector('.tag-filter-chip[data-tag="work"]').click()"""
            )
            await page.wait_for(
                "document.querySelectorAll('.entry-list-item').length === 1 "
                "&& document.querySelector('#entries-status').textContent === '1 matching entry'"
            )
            combined_state = await page.evaluate(
                """(() => ({
                    titles: Array.from(document.querySelectorAll('.entry-item-title'))
                        .map((el) => el.textContent),
                    workPressed: document.querySelector('.tag-filter-chip[data-tag="work"]')
                        .getAttribute('aria-pressed'),
                }))()"""
            )
            assert combined_state["titles"] == ["Evening Marathon Prep"]
            assert combined_state["workPressed"] == "true"

            # 4. Combined criteria with no results -> clear empty state
            await page.evaluate(
                """(() => {
                    const input = document.querySelector('#entries-search');
                    input.value = 'park';
                    input.dispatchEvent(new Event('input', { bubbles: true }));
                })()"""
            )
            await page.wait_for(
                "document.querySelectorAll('.entry-list-item').length === 0 "
                "&& document.querySelector('#entries-status').textContent.includes('park')"
            )
            empty_state = await page.evaluate(
                """(() => ({
                    status: document.querySelector('#entries-status').textContent,
                    clearHidden: document.querySelector('#filter-actions-row').hidden,
                }))()"""
            )
            assert empty_state["status"] == 'No entries match "park" with tag "work".'
            assert empty_state["clearHidden"] is False

            # 5. Clicking Clear filters restores full list and resets inputs
            await page.evaluate(
                "document.querySelector('#clear-filters-button').click()"
            )
            await page.wait_for(
                "document.querySelectorAll('.entry-list-item').length === 3 "
                "&& document.querySelector('#filter-actions-row').hidden === true"
            )
            cleared_state = await page.evaluate(
                """(() => ({
                    searchValue: document.querySelector('#entries-search').value,
                    pressedCount: document.querySelectorAll('.tag-filter-chip[aria-pressed="true"]').length,
                    statusHidden: document.querySelector('#entries-status').hidden,
                }))()"""
            )
            assert cleared_state["searchValue"] == ""
            assert cleared_state["pressedCount"] == 0
            assert cleared_state["statusHidden"] is True

            # 6. Tag-only filter and toggling the active Tag chip off restores full list
            await page.evaluate(
                """document.querySelector('.tag-filter-chip[data-tag="rest"]').click()"""
            )
            await page.wait_for(
                "document.querySelectorAll('.entry-list-item').length === 1"
            )
            assert await page.evaluate(
                "document.querySelector('.entry-item-title').textContent"
            ) == "Quiet Sunday Coffee"

            await page.evaluate(
                """document.querySelector('.tag-filter-chip[data-tag="rest"]').click()"""
            )
            await page.wait_for(
                "document.querySelectorAll('.entry-list-item').length === 3"
            )

    with _LiveServer(app) as server, _HeadlessBrowser(browser_exe) as ws_url:
        asyncio.run(_run_assertions(ws_url, server.url))


def test_browser_insights_dashboard_empty_and_populated(monkeypatch, tmp_path):
    browser_exe = _find_browser()
    if browser_exe is None:
        pytest.skip("No Chromium-based browser found for CDP browser test.")

    journals_dir = tmp_path / "journal"
    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    monkeypatch.setattr(main, "check_llama_server", lambda *args, **kwargs: True)

    # Fix local time to morning of June 15 so June 13 + June 14 (with a 01:30
    # late-night Entry on June 15 bucketing to June 14) yields a 2-day Streak
    # while June 15 is still unwritten.
    fixed_now = datetime(2026, 6, 15, 9, 0).astimezone()
    monkeypatch.setattr(main, "_current_time", lambda: fixed_now)

    # 1. Empty journal
    empty_app = main.create_app(
        Settings(journals_dir=str(journals_dir), day_boundary_hour=4)
    )

    async def _run_empty(ws_url: str, base_url: str) -> None:
        async with _CDPPage(ws_url) as page:
            await page.set_viewport(1280, 900)
            await page.send("Page.navigate", {"url": base_url})
            await page.wait_for(
                "document.querySelector('#entries-status')?.textContent === 'No saved entries yet.'"
            )

            await page.evaluate("document.querySelector('#insights-button').click()")
            await page.wait_for(
                "document.querySelector('#insights-view').hidden === false "
                "&& document.querySelector('#insights-empty').hidden === false"
            )

            empty_state = await page.evaluate(
                """(() => ({
                    recordHidden: document.querySelector('#record-view').hidden,
                    insightsPressed: document.querySelector('#insights-button').getAttribute('aria-pressed'),
                    streak: document.querySelector('#insights-streak-value').textContent,
                    entries: document.querySelector('#insights-total-entries').textContent,
                    words: document.querySelector('#insights-total-words').textContent,
                    emptyHidden: document.querySelector('#insights-empty').hidden,
                    moodSectionHidden: document.querySelector('#insights-mood-section').hidden,
                    tagsSectionHidden: document.querySelector('#insights-tags-section').hidden,
                }))()"""
            )
            assert empty_state == {
                "recordHidden": True,
                "insightsPressed": "true",
                "streak": "0 days",
                "entries": "0",
                "words": "0",
                "emptyHidden": False,
                "moodSectionHidden": True,
                "tagsSectionHidden": True,
            }

    with _LiveServer(empty_app) as server, _HeadlessBrowser(browser_exe) as ws_url:
        asyncio.run(_run_empty(ws_url, server.url))

    # 2. Populated journal with Mood/Valence, frequent Tags, and Streak boundary
    entry_day1 = _write_entry(
        journals_dir,
        created_at=datetime(2026, 6, 13, 21, 0).astimezone(),
        title="Anxious Sprint Close",
        mood="anxious",
        tags=["work", "focus", "sleep"],
        summary="Felt tense wrapping up the sprint.",
        raw_transcript="One two three.",  # 3 words
    )
    entry_day2_evening = _write_entry(
        journals_dir,
        created_at=datetime(2026, 6, 14, 21, 0).astimezone(),
        title="Reflective Walk",
        mood="reflective",
        tags=["work", "rest", "walk"],
        summary="A slow walk cleared my head.",
        raw_transcript="Four five six seven.",  # 4 words
    )
    entry_day2_late = _write_entry(
        journals_dir,
        created_at=datetime(2026, 6, 15, 1, 30).astimezone(),
        title="Grateful Late Night",
        mood="grateful",
        tags=["work", "rest", "family"],
        summary="Winding down after midnight, thankful for good company.",
        raw_transcript="Eight nine ten eleven twelve.",  # 5 words
    )

    populated_app = main.create_app(
        Settings(journals_dir=str(journals_dir), day_boundary_hour=4)
    )

    async def _run_populated(ws_url: str, base_url: str) -> None:
        async with _CDPPage(ws_url) as page:
            await page.set_viewport(1280, 900)
            await page.send("Page.navigate", {"url": base_url})
            await page.wait_for("document.querySelectorAll('.entry-list-item').length === 3")

            await page.evaluate("document.querySelector('#insights-button').click()")
            await page.wait_for(
                "document.querySelector('#insights-view').hidden === false "
                "&& document.querySelectorAll('.mood-chart-point').length === 3"
            )

            populated = await page.evaluate(
                """(() => ({
                    streak: document.querySelector('#insights-streak-value').textContent,
                    entries: document.querySelector('#insights-total-entries').textContent,
                    words: document.querySelector('#insights-total-words').textContent,
                    emptyHidden: document.querySelector('#insights-empty').hidden,
                    moodSectionHidden: document.querySelector('#insights-mood-section').hidden,
                    tagsSectionHidden: document.querySelector('#insights-tags-section').hidden,
                    points: Array.from(document.querySelectorAll('.mood-chart-point')).map((pt) => ({
                        entryId: pt.dataset.entryId,
                        mood: pt.dataset.mood,
                        valence: pt.dataset.valence,
                        journalDay: pt.dataset.journalDay,
                        cx: Number(pt.getAttribute('cx')),
                        cy: Number(pt.getAttribute('cy')),
                    })),
                    tags: Array.from(document.querySelectorAll('.frequent-tag-button')).map((btn) => ({
                        tag: btn.dataset.tag,
                        count: Number(btn.dataset.count),
                    })),
                }))()"""
            )
            assert populated["streak"] == "2 days"
            assert populated["entries"] == "3"
            assert populated["words"] == "12"
            assert populated["emptyHidden"] is True
            assert populated["moodSectionHidden"] is False
            assert populated["tagsSectionHidden"] is False

            # Points are chronological, with late-night entry bucketed to 2026-06-14,
            # and Y positions ordered positive (+1) above neutral (0) above negative (-1).
            assert [
                (p["entryId"], p["mood"], p["valence"], p["journalDay"])
                for p in populated["points"]
            ] == [
                (entry_day1["id"], "anxious", "-1", "2026-06-13"),
                (entry_day2_evening["id"], "reflective", "0", "2026-06-14"),
                (entry_day2_late["id"], "grateful", "1", "2026-06-14"),
            ]
            assert populated["points"][2]["cy"] < populated["points"][1]["cy"] < populated["points"][0]["cy"]
            # Time-scaled X-axis: 24h gap (day 1 -> day 2) is wider than 4.5h gap (evening -> late night).
            assert (
                populated["points"][1]["cx"] - populated["points"][0]["cx"]
                > populated["points"][2]["cx"] - populated["points"][1]["cx"]
            )

            assert populated["tags"][:2] == [
                {"tag": "work", "count": 3},
                {"tag": "rest", "count": 2},
            ]

            # Clicking a frequent Tag filters the sidebar by that Tag
            await page.evaluate(
                """document.querySelector('.frequent-tag-button[data-tag="rest"]').click()"""
            )
            await page.wait_for("document.querySelectorAll('.entry-list-item').length === 2")

            # Clicking a point on the Mood chart opens that Entry in the detail view
            await page.evaluate(
                f"""document.querySelector('.mood-chart-point[data-entry-id="{entry_day2_late["id"]}"]').dispatchEvent(new MouseEvent('click', {{ bubbles: true }}))"""
            )
            await page.wait_for(
                "document.querySelector('#entry-detail-view').hidden === false "
                "&& document.querySelector('#detail-title').textContent === 'Grateful Late Night'"
            )
            assert await page.evaluate("document.querySelector('#insights-view').hidden") is True

            # Returning to Insights and clicking Back to record restores record view
            await page.evaluate("document.querySelector('#insights-button').click()")
            await page.wait_for("document.querySelector('#insights-view').hidden === false")
            await page.evaluate("document.querySelector('#insights-back-button').click()")
            await page.wait_for(
                "document.querySelector('#record-view').hidden === false "
                "&& document.querySelector('#insights-view').hidden === true"
            )

    with _LiveServer(populated_app) as server, _HeadlessBrowser(browser_exe) as ws_url:
        asyncio.run(_run_populated(ws_url, server.url))


def test_browser_export_links_download_json_markdown_and_zip(monkeypatch, tmp_path):
    browser_exe = _find_browser()
    if browser_exe is None:
        pytest.skip("No Chromium-based browser available for headless acceptance tests.")

    journals_dir = tmp_path / "journal"
    entry = _write_entry(
        journals_dir,
        created_at=datetime(2026, 6, 15, 21, 0).astimezone(),
        title="Exportable Evening",
        mood="grateful",
        tags=["backup", "evening", "rest"],
        summary="A calm evening worth backing up.",
        raw_transcript="Feeling calm and ready to back up my entries.",
        action_items=["Verify backup"],
    )

    monkeypatch.setattr(main, "_load_transcriber", lambda settings: None)
    monkeypatch.setattr(main, "check_llama_server", lambda *args, **kwargs: True)
    app = main.create_app(Settings(journals_dir=str(journals_dir), day_boundary_hour=4))

    async def _run(ws_url: str, base_url: str) -> tuple[dict[str, str], dict[str, str]]:
        async with _CDPPage(ws_url) as page:
            await page.set_viewport(1280, 900)
            await page.send("Page.navigate", {"url": base_url})
            await page.wait_for("document.querySelectorAll('.entry-list-item').length === 1")

            sidebar_links = await page.evaluate(
                """(() => ({
                    json: document.querySelector('#export-json-link').getAttribute('href'),
                    markdown: document.querySelector('#export-markdown-link').getAttribute('href'),
                    zip: document.querySelector('#export-zip-link').getAttribute('href'),
                }))()"""
            )
            assert sidebar_links == {
                "json": "/export?format=json",
                "markdown": "/export?format=markdown",
                "zip": "/export?format=zip",
            }

            # Open the Entry detail view and check the per-Entry export links
            await page.evaluate("document.querySelector('.entry-list-item').click()")
            await page.wait_for(
                "document.querySelector('#entry-detail-view').hidden === false "
                "&& document.querySelector('#detail-title').textContent === 'Exportable Evening'"
            )
            detail_export_links = await page.evaluate(
                """(() => ({
                    markdown: document.querySelector('#export-entry-markdown-link').getAttribute('href'),
                    text: document.querySelector('#export-entry-text-link').getAttribute('href'),
                    pdf: document.querySelector('#export-entry-pdf-link').getAttribute('href'),
                }))()"""
            )
            assert detail_export_links == {
                "markdown": f"/entries/{entry['id']}/export?format=markdown",
                "text": f"/entries/{entry['id']}/export?format=text",
                "pdf": f"/entries/{entry['id']}/export?format=pdf",
            }
            return sidebar_links, detail_export_links

    with _LiveServer(app) as server, _HeadlessBrowser(browser_exe) as ws_url:
        sidebar_links, detail_export_links = asyncio.run(_run(ws_url, server.url))

        # Verify each advertised link serves the expected format and content
        json_resp = httpx.get(f"{server.url}{sidebar_links['json']}")
        assert json_resp.status_code == 200
        assert json_resp.json()["entry_count"] == 1
        assert json_resp.json()["entries"][0]["id"] == entry["id"]

        md_resp = httpx.get(f"{server.url}{sidebar_links['markdown']}")
        assert md_resp.status_code == 200
        assert "# Exportable Evening" in md_resp.text

        zip_resp = httpx.get(f"{server.url}{sidebar_links['zip']}")
        assert zip_resp.status_code == 200
        with zipfile.ZipFile(io.BytesIO(zip_resp.content), "r") as archive:
            assert archive.namelist() == [f"2026-06-15_exportable-evening_{entry['id'][:8]}.md"]

        single_md_resp = httpx.get(f"{server.url}{detail_export_links['markdown']}")
        assert single_md_resp.status_code == 200
        assert "# Exportable Evening" in single_md_resp.text

        single_txt_resp = httpx.get(f"{server.url}{detail_export_links['text']}")
        assert single_txt_resp.status_code == 200
        assert single_txt_resp.headers["content-type"].startswith("text/plain")
        assert "Exportable Evening" in single_txt_resp.text
        assert "Feeling calm and ready to back up my entries." in single_txt_resp.text

        single_pdf_resp = httpx.get(f"{server.url}{detail_export_links['pdf']}")
        assert single_pdf_resp.status_code == 200
        assert single_pdf_resp.headers["content-type"] == "application/pdf"
        assert single_pdf_resp.content.startswith(b"%PDF-1.4\n")
        assert b"Exportable Evening" in single_pdf_resp.content


def test_browser_optional_prompt_flow_and_detail_display(monkeypatch, tmp_path):
    browser_exe = _find_browser()
    if browser_exe is None:
        pytest.skip("No Chromium-based browser available for headless acceptance tests.")

    from backend import stt
    from backend.prompts import DEFAULT_PROMPTS

    journals_dir = tmp_path / "journal"
    # Pre-seed a legacy Entry JSON file without a `prompt` field.
    legacy_entry = _write_entry(
        journals_dir,
        created_at=datetime(2026, 6, 14, 21, 0).astimezone(),
        title="Entry Without Prompt",
        mood="neutral",
        tags=["quiet", "evening", "rest"],
        summary="A regular evening without a prompt.",
        raw_transcript="Just a normal quiet night.",
    )
    assert "prompt" not in legacy_entry

    transcript_text = "I appreciated the quiet walk after dinner."
    chosen_prompt = DEFAULT_PROMPTS[2]
    process_calls: list[dict] = []

    class _FakeTranscriber:
        device = "cpu"

        def transcribe(self, audio_path):
            return stt.TranscriptionResult(
                transcript=transcript_text,
                audio_duration_seconds=14.0,
            )

    def fake_process_transcript(transcript, settings, *, existing_tags=(), prompt=None, **kwargs):
        process_calls.append({"transcript": transcript, "prompt": prompt})
        return Draft(
            title="Quiet Dinner Walk",
            summary="A quiet walk after dinner helped me unwind.",
            mood="grateful",
            tags=["evening", "walking", "gratitude"],
            action_items=[],
        )

    monkeypatch.setattr(main, "_load_transcriber", lambda settings: _FakeTranscriber())
    monkeypatch.setattr(main, "check_llama_server", lambda *args, **kwargs: True)
    monkeypatch.setattr(main, "process_transcript", fake_process_transcript)

    app = main.create_app(Settings(journals_dir=str(journals_dir), day_boundary_hour=4))

    async def _run(ws_url: str, base_url: str) -> None:
        async with _CDPPage(ws_url) as page:
            await page.set_viewport(1280, 900)
            await page.send("Page.navigate", {"url": base_url})
            await page.wait_for(
                "document.querySelectorAll('.entry-list-item').length === 1 "
                "&& !document.querySelector('#record-button').disabled "
                "&& !document.querySelector('#show-prompt-button').disabled"
            )

            # 1. Default state: no Prompt active, recording button is immediately usable
            initial = await page.evaluate(
                """(() => ({
                    showBtnHidden: document.querySelector('#show-prompt-button').hidden,
                    activeCardHidden: document.querySelector('#prompt-active-card').hidden,
                    recordDisabled: document.querySelector('#record-button').disabled,
                }))()"""
            )
            assert initial == {
                "showBtnHidden": False,
                "activeCardHidden": True,
                "recordDisabled": False,
            }

            # 2. Show, cycle, select, and dismiss a Prompt
            await page.evaluate("document.querySelector('#show-prompt-button').click()")
            await page.wait_for("document.querySelector('#prompt-active-card').hidden === false")
            first_prompt = await page.evaluate(
                "document.querySelector('#active-prompt-text').textContent"
            )
            assert first_prompt == DEFAULT_PROMPTS[0]

            await page.evaluate("document.querySelector('#cycle-prompt-button').click()")
            second_prompt = await page.evaluate(
                "document.querySelector('#active-prompt-text').textContent"
            )
            assert second_prompt == DEFAULT_PROMPTS[1]

            await page.evaluate(
                f"""(() => {{
                    const select = document.querySelector('#prompt-select');
                    select.value = {json.dumps(chosen_prompt)};
                    select.dispatchEvent(new Event('change', {{ bubbles: true }}));
                }})()"""
            )
            selected_prompt = await page.evaluate(
                "document.querySelector('#active-prompt-text').textContent"
            )
            assert selected_prompt == chosen_prompt

            await page.evaluate("document.querySelector('#dismiss-prompt-button').click()")
            dismissed = await page.evaluate(
                """(() => ({
                    showBtnHidden: document.querySelector('#show-prompt-button').hidden,
                    activeCardHidden: document.querySelector('#prompt-active-card').hidden,
                }))()"""
            )
            assert dismissed == {"showBtnHidden": False, "activeCardHidden": True}

            # 3. Re-enable and choose a Prompt, then record -> transcribe -> process -> save
            await page.evaluate("document.querySelector('#show-prompt-button').click()")
            await page.evaluate(
                f"""(() => {{
                    const select = document.querySelector('#prompt-select');
                    select.value = {json.dumps(chosen_prompt)};
                    select.dispatchEvent(new Event('change', {{ bubbles: true }}));
                }})()"""
            )

            # Stub browser media capture so the real UI recording flow runs end-to-end
            await page.evaluate(
                """(() => {
                    Object.defineProperty(navigator, 'mediaDevices', {
                        configurable: true,
                        value: {
                            getUserMedia: async () => ({
                                getAudioTracks: () => [{ stop() {} }],
                                getTracks: () => [{ stop() {} }],
                            }),
                        },
                    });
                    class FakeMediaRecorder extends EventTarget {
                        constructor() {
                            super();
                            this.state = 'inactive';
                            this.mimeType = 'audio/webm';
                        }
                        static isTypeSupported() { return true; }
                        start() { this.state = 'recording'; }
                        stop() {
                            this.state = 'inactive';
                            const dataEvent = new Event('dataavailable');
                            dataEvent.data = new Blob(['fake-audio'], { type: 'audio/webm' });
                            this.dispatchEvent(dataEvent);
                            this.dispatchEvent(new Event('stop'));
                        }
                    }
                    window.MediaRecorder = FakeMediaRecorder;
                })()"""
            )

            await page.evaluate("document.querySelector('#record-button').click()")
            await page.wait_for(
                "document.querySelector('#record-button').getAttribute('aria-pressed') === 'true'"
            )
            await page.evaluate("document.querySelector('#record-button').click()")
            await page.wait_for("document.querySelector('#review-panel').hidden === false")

            await page.evaluate("document.querySelector('#transcribe-button').click()")
            await page.wait_for(
                "document.querySelector('#transcript-panel').hidden === false "
                "&& document.querySelector('#transcript-text').value.length > 0"
            )
            await page.evaluate("document.querySelector('#process-button').click()")
            await page.wait_for("document.querySelector('#draft-panel').hidden === false")

            draft_state = await page.evaluate(
                """(() => ({
                    promptSectionHidden: document.querySelector('#draft-prompt-section').hidden,
                    promptText: document.querySelector('#draft-prompt-text').textContent,
                    transcriptValue: document.querySelector('#transcript-text').value,
                }))()"""
            )
            assert draft_state["promptSectionHidden"] is False
            assert draft_state["promptText"] == chosen_prompt
            assert draft_state["transcriptValue"] == transcript_text
            assert chosen_prompt not in draft_state["transcriptValue"]

            await page.evaluate("document.querySelector('#save-entry-button').click()")
            await page.wait_for("document.querySelectorAll('.entry-list-item').length === 2")

            # After saving, the Prompt picker resets so the next Recording defaults to no Prompt
            after_save_prompt = await page.evaluate(
                """(() => ({
                    showBtnHidden: document.querySelector('#show-prompt-button').hidden,
                    activeCardHidden: document.querySelector('#prompt-active-card').hidden,
                }))()"""
            )
            assert after_save_prompt == {"showBtnHidden": False, "activeCardHidden": True}

            # 4. Open newly saved Entry with Prompt -> Prompt section shown, Transcript clean
            await page.evaluate(
                """Array.from(document.querySelectorAll('.entry-list-item'))
                    .find((el) => el.textContent.includes('Quiet Dinner Walk'))
                    .click()"""
            )
            await page.wait_for(
                "document.querySelector('#entry-detail-view').hidden === false "
                "&& document.querySelector('#detail-title').textContent === 'Quiet Dinner Walk'"
            )
            detail_with = await page.evaluate(
                """(() => ({
                    promptHidden: document.querySelector('#detail-prompt-section').hidden,
                    promptText: document.querySelector('#detail-prompt').textContent,
                    transcript: document.querySelector('#detail-transcript').textContent,
                }))()"""
            )
            assert detail_with == {
                "promptHidden": False,
                "promptText": chosen_prompt,
                "transcript": transcript_text,
            }

            # 5. Open legacy Entry without Prompt -> Prompt section omitted
            await page.evaluate(
                f"""document.querySelector(".entry-list-item[data-entry-id='{legacy_entry["id"]}']").click()"""
            )
            await page.wait_for(
                "document.querySelector('#detail-title').textContent === 'Entry Without Prompt'"
            )
            detail_without = await page.evaluate(
                """(() => ({
                    promptHidden: document.querySelector('#detail-prompt-section').hidden,
                    promptText: document.querySelector('#detail-prompt').textContent,
                }))()"""
            )
            assert detail_without == {"promptHidden": True, "promptText": ""}

    with _LiveServer(app) as server, _HeadlessBrowser(browser_exe) as ws_url:
        asyncio.run(_run(ws_url, server.url))

    assert len(process_calls) == 1
    assert process_calls[0]["prompt"] == chosen_prompt
    assert process_calls[0]["transcript"] == transcript_text



def test_browser_desktop_lan_phone_capture_settings_and_cert_instructions(tmp_path, monkeypatch):
    browser_exe = _find_browser()
    if browser_exe is None:
        pytest.skip("No Chromium-based browser available for browser acceptance tests.")

    journals_dir = tmp_path / "journals"
    settings = Settings(
        journals_dir=str(journals_dir),
        lan_capture_enabled=True,
        lan_capture_password="initial-lan-password",
    )
    monkeypatch.setattr(main, "check_llama_server", lambda *args, **kwargs: True)
    app = main.create_app(settings, transcriber_loader=lambda _s: None)

    async def _run(ws_url: str, base_url: str) -> None:
        async with _CDPPage(ws_url) as page:
            await page.set_viewport(1280, 900)
            await page.send("Page.navigate", {"url": base_url})
            await page.wait_for("document.body.dataset.clientMode === 'desktop'")
            await page.evaluate("document.querySelector('#lan-settings-button').click()")
            await page.wait_for(
                "document.querySelector('#lan-settings-view').hidden === false "
                "&& document.querySelector('#lan-cert-section').hidden === false"
            )

            lan_ui = await page.evaluate(
                """(() => ({
                    statusValue: document.querySelector('#lan-status-value').textContent,
                    fingerprint: document.querySelector('#lan-cert-fingerprint').textContent,
                    iosStepsCount: document.querySelectorAll('#lan-ios-steps li').length,
                    androidStepsCount: document.querySelectorAll('#lan-android-steps li').length,
                }))()"""
            )
            assert "Enabled (HTTPS" in lan_ui["statusValue"]
            assert len(lan_ui["fingerprint"]) > 20
            assert lan_ui["iosStepsCount"] >= 4
            assert lan_ui["androidStepsCount"] >= 3

            # Rotate the shared LAN password from the desktop UI.
            await page.evaluate(
                """(() => {
                    const input = document.querySelector('#lan-new-password');
                    input.value = 'rotated-lan-password';
                    document.querySelector('#lan-password-form').requestSubmit();
                })()"""
            )
            await page.wait_for(
                "document.querySelector('#lan-password-message').textContent.includes('LAN password updated')"
            )

    with _LiveServer(app) as server, _HeadlessBrowser(browser_exe) as ws_url:
        asyncio.run(_run(ws_url, server.url))

    assert app.state.lan_auth.verify_password("rotated-lan-password") is True
    assert app.state.lan_auth.verify_password("initial-lan-password") is False


def test_browser_opt_in_weekly_reviews_flow(tmp_path, monkeypatch):
    browser_exe = _find_browser()
    if browser_exe is None:
        pytest.skip("No Chromium-based browser available for browser acceptance tests.")

    journals_dir = tmp_path / "journals"
    entry = _write_entry(
        journals_dir,
        created_at=datetime(2026, 6, 10, 21, 0).astimezone(),
        title="Midweek Walk",
        mood="reflective",
        tags=["walk", "work", "rest"],
        summary="Took a long evening walk after wrapping up a tough sprint.",
        raw_transcript="Took a long evening walk after wrapping up a tough sprint.",
    )
    fixed_now = datetime(2026, 6, 15, 10, 0).astimezone()
    monkeypatch.setattr(main, "_current_time", lambda: fixed_now)

    generation_calls = 0

    def handler(request: httpx.Request) -> httpx.Response:
        nonlocal generation_calls
        if request.url.path.endswith("/health"):
            return httpx.Response(200, json={"status": "ok"})
        generation_calls += 1
        content = json.dumps(
            {
                "title": f"Week of June 8 (v{generation_calls})",
                "overview": "Evening walks offered a calm reset after focused work.",
                "themes": ["rest", "evening walks"],
                "highlights": ["Wrapped up the sprint cleanly."],
                "open_threads": ["Keep protecting evening downtime."],
            }
        )
        return httpx.Response(200, json={"choices": [{"message": {"content": content}}]})

    settings = Settings(journals_dir=str(journals_dir), day_boundary_hour=4)
    app = main.create_app(
        settings,
        transcriber_loader=lambda _s: None,
        llm_transport=httpx.MockTransport(handler),
    )

    async def _run(ws_url: str, base_url: str) -> None:
        async with _CDPPage(ws_url) as page:
            await page.set_viewport(1280, 900)
            await page.send("Page.navigate", {"url": base_url})
            await page.wait_for("document.body.dataset.clientMode === 'desktop'")

            # Open Weekly Reviews view: disabled by default, none generated or shown.
            await page.evaluate("document.querySelector('#weekly-reviews-button').click()")
            await page.wait_for(
                "document.querySelector('#weekly-reviews-view').hidden === false "
                "&& document.querySelector('#weekly-reviews-disabled-note').hidden === false"
            )
            initial = await page.evaluate(
                """(() => ({
                    checked: document.querySelector('#weekly-reviews-toggle').checked,
                    listHidden: document.querySelector('#weekly-reviews-list').hidden,
                    cardCount: document.querySelectorAll('.weekly-review-item').length,
                }))()"""
            )
            assert initial == {"checked": False, "listHidden": True, "cardCount": 0}

            # Opt in -> automatically catches up the completed 2026-06-08..2026-06-14 week.
            await page.evaluate("document.querySelector('#weekly-reviews-toggle').click()")
            await page.wait_for(
                "document.querySelectorAll('.weekly-review-item').length === 1"
            )
            first_card = await page.evaluate(
                """(() => {
                    const card = document.querySelector('.weekly-review-item');
                    return {
                        weekStart: card.dataset.weekStart,
                        outdated: card.dataset.outdated,
                        badge: card.querySelector('.weekly-review-badge').textContent,
                        title: card.querySelector('.weekly-review-title').textContent,
                        editableInputs: card.querySelectorAll('input, textarea, [contenteditable="true"]').length,
                    };
                })()"""
            )
            assert first_card == {
                "weekStart": "2026-06-08",
                "outdated": "false",
                "badge": "Model interpretation",
                "title": "Week of June 8 (v1)",
                "editableInputs": 0,
            }

            # Edit the source Entry -> Weekly Review is marked outdated.
            await page.evaluate(
                f"""fetch('/entries/{entry["id"]}', {{
                    method: 'PATCH',
                    headers: {{ 'Content-Type': 'application/json' }},
                    body: JSON.stringify({{ title: 'Midweek Walk Updated' }})
                }})"""
            )
            await page.evaluate("document.querySelector('#weekly-reviews-button').click()")
            await page.wait_for(
                "document.querySelector('.weekly-review-item')?.dataset.outdated === 'true'"
            )

            # Clicking Regenerate shows confirmation first without calling the model yet.
            await page.evaluate("document.querySelector('.weekly-review-regenerate-button').click()")
            await page.wait_for(
                "document.querySelector('.weekly-review-regen-confirm').hidden === false"
            )
            assert generation_calls == 1

            # Confirm regenerate -> updates title and clears outdated badge.
            await page.evaluate(
                "document.querySelector('.weekly-review-confirm-regenerate-button').click()"
            )
            await page.wait_for(
                "document.querySelector('.weekly-review-title')?.textContent === 'Week of June 8 (v2)' "
                "&& document.querySelector('.weekly-review-item')?.dataset.outdated === 'false'"
            )

            # Delete review with confirmation -> removed from list.
            await page.evaluate("document.querySelector('.weekly-review-delete-button').click()")
            await page.wait_for(
                "document.querySelector('.weekly-review-delete-confirm').hidden === false"
            )
            await page.evaluate(
                "document.querySelector('.weekly-review-confirm-delete-button').click()"
            )
            await page.wait_for(
                "document.querySelectorAll('.weekly-review-item').length === 0 "
                "&& document.querySelector('#weekly-reviews-empty').hidden === false"
            )

    with _LiveServer(app) as server, _HeadlessBrowser(browser_exe) as ws_url:
        asyncio.run(_run(ws_url, server.url))

    assert generation_calls == 2
