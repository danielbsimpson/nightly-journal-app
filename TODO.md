# Voice Journal — Project TODO

A local-first app to record your thoughts via speech, then automatically summarize, organize, and save them as structured journal entries — powered by Whisper and llama.cpp.

Read [GLOSSARY.md](./GLOSSARY.md) first. *Entry*, *Draft*, *Recording*, *Transcript*, and *Journal Day* all have precise meanings, and the tasks below assume them.

**MVP cut line:** Phases 1–5 plus the MVP slice of Phase 6. Everything marked *post-MVP* stays untouched until the core loop — record → transcribe → process → save → read — works end to end. The dashboard and export features are the easiest places to burn effort before the thing that matters is proven.

---

## Phase 1 — Repo Setup

- [x] Initialize repository: `git init nightly-journal-app`
- [x] Add `README.md` with project overview and setup instructions
- [x] Add `GLOSSARY.md` defining the domain vocabulary
- [x] Record the non-obvious decisions as ADRs in `docs/adr/`
- [x] Create the storage folders: `journals/` and `journals/.trash/`, each with a `.gitkeep` (`backend/`, `frontend/`, and `scripts/` arrive with their first real files — git can't track empty directories)
- [x] Add `.gitignore` (node_modules, __pycache__, .env, journals/, *.wav, *.mp3, *.webm)
- [x] Add `LICENSE` file
- [x] Pin Python version with `.python-version`
- [x] Add `.env.example` with all config variables documented, including `RETAIN_AUDIO`, `DAY_BOUNDARY_HOUR`, and `BACKEND_HOST=127.0.0.1`
- [x] Add `requirements.txt`

- [x] Commit the Phase 1 files

**Human-only follow-up:**

- [ ] Confirm the `LICENSE` copyright holder — currently "Daniel Simpson", inferred from the repo URL rather than confirmed *(human-only)*

```
nightly-journal-app/
├── frontend/                   # Web UI
│   ├── index.html
│   ├── style.css
│   └── app.js
├── backend/
│   ├── main.py                 # FastAPI entrypoint
│   ├── config.py               # Runtime settings and payload limits
│   ├── errors.py               # Consistent Author-safe error handling & size middleware
│   ├── stt.py                  # Whisper transcription
│   ├── llm.py                  # llama.cpp summarize/organize client
│   ├── journal.py              # Entry creation, storage, retrieval
│   ├── export.py               # Portable JSON, Markdown, ZIP, text, and PDF export
│   ├── index.py                # In-memory entry index, built at startup
│   └── models.py               # Pydantic data models
├── journals/                   # Local storage for entries (gitignored)
│   ├── .trash/                 # Deleted entries, kept for recovery
│   └── .gitkeep
├── docs/
│   └── adr/                    # Architecture decision records
├── scripts/
│   ├── setup.sh                # One-shot install script (macOS/Linux)
│   ├── setup.ps1               # One-shot install script (Windows)
│   ├── dev.ps1                 # Dev launcher (Windows)
│   └── clean.py                # Cache cleanup helper
├── Makefile
├── .env.example
├── requirements.txt
├── GLOSSARY.md
├── TODO.md
└── README.md
```

---

## Phase 2 — Audio Recording (Frontend)

- [x] Call `/health` on page load; enable recording/transcription only when `transcription.ready` is true, and enable processing only when `processing.ready` is true
- [x] Implement `MediaRecorder` API in `app.js` to capture mic audio
- [x] Add a large, prominent record button with clear start/stop states
- [x] Show a live recording timer while capturing
- [x] Animate a waveform during recording (Web Audio API + canvas or CSS bars)
- [x] Save the Recording as a `webm` or `wav` blob in memory
- [x] Allow the user to preview/playback the Recording before submitting
- [x] Add a "re-record" option to discard and start over
- [x] POST the blob to `/transcribe`
- [x] Treat the client-side timer as a UI hint only — the backend measures the authoritative duration

---

## Phase 3 — Speech-to-Text (Whisper)

- [x] Install faster-whisper: `pip install faster-whisper`
- [x] Write `backend/stt.py` with a `transcribe(audio_path)` function returning transcript **and** measured duration
- [x] Add `/transcribe` POST endpoint in `main.py` — accept audio, return both
- [x] Load the model at startup, not on first request, so failures surface before anyone records
- [x] Default `WHISPER_DEVICE=auto`: prefer CUDA, fall back to CPU with a loud warning rather than crashing
- [x] Report the device actually in use via `/health`
- [x] Return HTTP 200 from `/health` whenever the API is responsive, with `status` set to `ready` or `degraded` and separate transcription and processing readiness
- [x] Check llama-server reachability at startup and on each `/health` request with a 2-second timeout; keep the backend running in degraded state if it is unavailable
- [x] Save the Recording temporarily, transcribe, then delete it — unless `RETAIN_AUDIO=true`
- [x] Enforce the 2-second minimum here, using the measured duration
- [x] Stop browser recording at 10 minutes and reject backend-measured audio longer than 600 seconds; do not auto-submit when the UI stops
- [x] Choose default model size (`base` is a good balance of speed vs accuracy)
- [x] Make model size configurable via `.env` (`WHISPER_MODEL=base`)
- [x] Handle errors gracefully: empty audio, too-short clips, noisy input
- [x] Return the Transcript to the frontend and display it for review before processing

---

## Phase 4 — LLM Processing (llama.cpp)

- [x] Run `llama-server` (from `C:\llama.cpp`) with a GGUF model — e.g. `llama-server -hf <user>/<repo-GGUF> --port 8080 --jinja` or `llama-server -m <path-to-model.gguf> --port 8080 --jinja` — reusing the model already downloaded for other projects rather than fetching a new one
- [x] Write `backend/llm.py` talking to llama-server's OpenAI-compatible `/v1/chat/completions`, using JSON-schema constrained output (`response_format: { "type": "json_schema", ... }`, backed by llama.cpp's GBNF grammars)
- [x] Design and test the core prompt (see Prompt Design section below)
- [x] Add `/process` POST endpoint — accept a Transcript, return a **Draft**; never write to disk
- [x] Validate the response against the Pydantic schema
- [x] On validation failure, retry **once** with a repair prompt, then fail with a clear error
- [x] On failure, keep the Transcript in the Draft so the user never loses a transcription
- [x] Return `{ "error": { "code": "...", "message": "...", "retryable": true } }` for failures: `503 LLM_UNAVAILABLE`, `502 PROCESSING_FAILED` after repair, or `504 PROCESSING_TIMEOUT`
- [x] Enforce one 120-second total `/process` deadline, including the optional repair attempt; make failures user-retryable without exposing raw provider errors or returning a partial Draft
- [x] Return the complete object — no streaming (parsing partial JSON isn't worth the complexity)
- [x] Make the llama-server URL, model, and temperature configurable via `.env` (`LLAMA_SERVER_URL`, `LLAMA_MODEL`, `LLAMA_TEMPERATURE`)
- [x] Grow the existing readiness probe (`check_llama_server`, wired into startup and `/health` in Phase 3) into the full client, so a down server degrades processing without blocking transcription
- [x] Test with multiple GGUF models and document quality differences in README

### Prompt Design

- [x] **Single structured prompt** returning one JSON object — not separate calls per field
- [x] **System prompt** establishing a thoughtful, non-judgmental journaling assistant persona
- [x] **Summarization** — condense rambling thoughts into a clean, first-person paragraph
- [x] **Title generation** — a short, meaningful title (max 10 words)
- [x] **Mood detection** — constrained to the fixed enum; reject anything outside it
- [x] **Tag extraction** — 3–5 lowercase topic tags
- [x] Pass the author's existing tags into the prompt as preferred vocabulary, to stop `mental health` / `mental-health` / `wellbeing` drift
- [x] **Action items** — extract any tasks or commitments mentioned (may be empty)

---

## Phase 5 — Journal Entry Storage

- [x] Define the Entry schema in `backend/models.py`:
  - `id` (uuid)
  - `created_at` (ISO timestamp, UTC)
  - `edited_at` (ISO timestamp, nullable — set on first PATCH)
  - `title` (LLM-generated)
  - `raw_transcript` (verbatim from Whisper, immutable)
  - `summary` (LLM-processed)
  - `mood` (closed enum with a valence of −1 / 0 / +1)
  - `tags` (list of strings)
  - `action_items` (optional list)
  - `audio_duration_seconds` (measured by the backend)
- [x] Write `backend/journal.py` with save, load, list, delete functions
- [x] Store entries as `journals/YYYY-MM-DD_slug_ab12cd34.json`, where the suffix is the first 8 chars of the uuid ([ADR 0001](./docs/adr/0001-entry-filename-identity.md))
- [x] Resolve an Entry by ID via directory glob on that suffix — no index file
- [x] Build an in-memory index at startup by parsing every file once; update it on write
- [x] Implement Journal Day bucketing from `DAY_BOUNDARY_HOUR` in local time ([ADR 0002](./docs/adr/0002-journal-day-boundary.md))
- [x] Add `POST /entries` — commit a reviewed Draft to disk
- [x] Add `/entries` GET endpoint — return list of all entries (metadata only, served from the index)
- [x] Add `/entries/{id}` GET endpoint — return full entry by ID
- [x] Add `/entries/{id}` DELETE endpoint — move the file to `journals/.trash/`, don't unlink
- [x] Add `/entries/{id}` PATCH endpoint — allow editing title, summary, mood, tags, action items
- [x] Reject PATCH attempts on `raw_transcript`, `id`, `created_at`, `audio_duration_seconds`
- [x] Set `edited_at` on first PATCH
- [x] Ensure `journals/` and `journals/.trash/` are created on startup if missing

---

## Phase 6 — Frontend Journal UI

### MVP slice

- [x] Build main layout: sidebar (entry list) + main panel (record / view entry)
- [x] **Recording panel:**
  - [x] Record button with animated state (idle → recording → processing)
  - [x] Display the Transcript once Whisper returns it
  - [x] Show the Draft once processing completes
  - [x] "Save entry" and "Discard" buttons — Save calls `POST /entries`
  - [x] Warn before navigating away with an unsaved Draft (it lives only in memory)
- [x] **Entry list (sidebar):**
  - [x] Show title, Journal Day, mood indicator, and tags per entry
  - [x] Group by Journal Day; sort by most recent
- [x] **Entry detail view:**
  - [x] Display title, date, mood, tags, and summary
  - [x] Collapsible section to show the raw Transcript
  - [x] Delete button with confirmation
- [x] Responsive layout — works well on both desktop and tablet

### Post-MVP

- [x] Filter by tag
- [x] Search by keyword across titles and summaries
- [x] Edit mode for title, summary, mood, and tags (never the Transcript)
- [x] Re-process button — re-runs the model over the stored Transcript and produces a **new Draft** to confirm, rather than overwriting in place (a hand-edited entry must not be silently destroyed)

---

## Phase 7 — Mood & Insights Dashboard *(post-MVP)*

- [x] Add a `/insights` GET endpoint that aggregates entry data
- [x] Build a simple dashboard view in the frontend:
  - [x] Mood over time chart, plotted on valence (−1 / 0 / +1)
  - [x] Most frequent tags (bar chart or tag cloud)
  - [x] Streak tracker — consecutive Journal Days with at least one Entry, counting the current day inclusive so the streak doesn't read 0 every morning
  - [x] Total entries count and total words recorded
- [x] Lightweight charting without a build step (implemented with inline SVG — no external CDN dependency)

---

## Phase 8 — Export & Backup *(post-MVP)*

- [x] Add `/export` GET endpoint that returns all entries as a single JSON file
- [x] Add Markdown export: render each entry as a `.md` file
- [x] Bundle multiple entries into a `.zip` for download
- [x] Optional: export a single entry as a formatted PDF
- [x] Optional: plain text export for import into Obsidian or Notion

---

## Phase 9 — DevEx & Tooling

- [x] Write `scripts/setup.sh` — install Python deps, check llama-server, create journals/ dir
- [x] Add `Makefile` targets: `make start`, `make backend`, `make frontend`, `make clean`
- [x] Add hot-reload for backend: `uvicorn --reload --host 127.0.0.1`
- [x] Serve frontend via FastAPI static files or a separate `live-server`
- [x] Write at least one full-pipeline integration test: record audio → transcribe → process → save → retrieve, injecting fake Whisper and llama.cpp dependencies
- [x] Keep routine API/pipeline tests independent of model downloads and services; add an opt-in live smoke test using a short audio fixture and fixed transcript, asserting non-empty transcription and a schema-valid Draft
- [x] Add a test that a Journal Day boundary case (00:40 entry) buckets to the previous day
- [x] Add basic input validation and error handling throughout the API
- [x] Lint with `ruff check backend/`

---

## Stretch Goals

These define the end-state product; see the README roadmap for the product vision.

- [ ] Opt-in desktop-only wake word, detected locally with a visible listening indicator; never save or transcribe audio before the wake word
- [ ] One optional neutral evening reminder at an Author-chosen time; never mention Streaks, and skip it after an Entry is saved for that Journal Day
- [ ] Local desktop text-to-speech for Summaries and Weekly Reviews
- [ ] Encrypt Entries and the search index at rest with a non-recoverable journal passphrase
- [ ] Semantic search across entries using local embeddings (`nomic-embed-text` via llama.cpp), with an encrypted index — the point at which the in-memory index should be revisited
- [ ] Opt-in Weekly Reviews for Monday–Sunday Journal Days: generate on first unlock after the week ends, catch up missed weeks, skip empty weeks, mark outdated when sources change, and allow regenerate/delete but not edit
- [ ] Installable desktop app packaging
- [x] Optional LAN phone capture: off by default, HTTPS with a guided local certificate, shared LAN password, all-phone sign-out on password change, capture/review/save only, no offline capture or archive browsing
- [ ] Allow a phone to enter the separate journal passphrase only to unlock saving for its current recording session; never store it on the phone
- [ ] Optional Prompts shown before recording and saved with the Entry as context, separate from the Transcript
- [ ] Include Prompts and Weekly Reviews in JSON/Markdown exports; derive optional PDF or app-specific files locally from the same content

Deliberately **not** planned: multi-user support. There is exactly one Author per installation, and adding users would change the storage model, the privacy model, and the meaning of a Streak.

---

## Stack Summary

| Layer | Tool | Notes |
|---|---|---|
| Audio recording | MediaRecorder API | Browser-native, no deps |
| Speech-to-text | faster-whisper | Local, GPU-accelerated with CPU fallback |
| LLM processing | llama.cpp (llama-server, GGUF) | Summarize, tag, detect mood; JSON-schema constrained output |
| Storage | JSON files on disk | Source of truth; portable, no DB needed |
| Indexing | In-memory, built at startup | Pure derived state — safe to throw away and rebuild |
| Backend | FastAPI + uvicorn | Lightweight Python API, bound to localhost |
| Frontend | Vanilla HTML/JS | Keep it simple, no framework needed |
| Charts | Inline SVG | Zero external dependencies, no build step |