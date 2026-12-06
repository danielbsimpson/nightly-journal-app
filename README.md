# Voice Journal

A local-first journaling app that turns your spoken thoughts into structured, searchable journal entries. Press record, speak freely, and let Whisper transcribe and llama.cpp summarize, tag, and organize everything — entirely on your own machine.

```
Microphone → Whisper (STT) → llama.cpp (LLM) → Structured Journal Entry → Local Storage
```

No cloud. No subscriptions. Everything runs on your own machine — see [Privacy & Threat Model](#privacy--threat-model) for exactly what that does and does not protect.

---

## What It Does

1. **Record** — hit the mic button and speak your thoughts, unfiltered
2. **Transcribe** — faster-whisper converts your speech to text locally; the audio itself is then discarded
3. **Process** — llama.cpp reads the transcript and produces a **draft** containing:
   - A clean, readable **summary**
   - A meaningful **title**
   - A **mood**, chosen from a fixed set (reflective, anxious, grateful, excited…)
   - **Topic tags** (work, health, relationships, goals…)
   - Any **action items** you mentioned
4. **Review & save** — you read the draft and either save it as a JSON file in your local `journals/` folder, or discard it
5. **Revisit** — browse past entries and correct anything the model got wrong
6. **Insights** — visualize mood trends, streaks, and frequent topics over time

The draft in step 4 lives in your browser and is never written to disk until you save it. The transcript, once saved, is never altered — see [What you can edit](#what-you-can-edit).

---

## Features

- 🎙 **Local speech-to-text** via faster-whisper — audio is transcribed on your machine, then deleted
- 🧠 **LLM-powered journaling** via llama.cpp — summarize, title, tag, and detect mood
- 📓 **Clean journal UI** with sidebar navigation and an entry detail view
- 💾 **Plain JSON storage** — no database, entries are readable files you own
- 🗑 **Recoverable deletes** — removed entries move to `journals/.trash/`, never straight to oblivion
- 🔒 **Runs entirely on localhost** — nothing is sent anywhere
- 📊 **Insights dashboard** — mood over time, frequent tags, and entry streaks
- 🔍 **Search and tag filtering** — find entries by keyword across titles and summaries or filter by tag
- 📤 **Export to Markdown, JSON, ZIP, PDF, or plain text** — download portable backups of all saved entries or export a single entry

---

## Requirements

- **OS:** Linux, macOS, or Windows (WSL2 recommended)
- **GPU:** Recommended — NVIDIA with 4 GB+ VRAM (CUDA 11.8+), or Apple Silicon (Metal). Not required: without one, Whisper falls back to CPU and simply runs slower.
- **Python:** 3.10+
- **Browser:** Any modern browser (Chrome/Edge preferred for mic permissions)

### Recommended GPU / model pairings

| GPU VRAM | Whisper model | LLM model (GGUF) |
|---|---|---|
| 4 GB | `base` | Mistral 7B (Q4) |
| 6 GB | `small` | Llama 3.1 8B (Q4) |
| 8 GB | `medium` | Llama 3.1 8B (Q5) |
| 16 GB+ | `large-v3` | Llama 3.3 70B (quantized) |

---

## Project Structure

```
nightly-journal-app/
├── frontend/
│   ├── index.html          # Main UI
│   ├── style.css
│   └── app.js              # Recording, API calls, UI logic
├── backend/
│   ├── main.py             # FastAPI app + route definitions
│   ├── config.py           # Runtime settings and payload limits
│   ├── errors.py           # Consistent Author-safe error handling & size middleware
│   ├── stt.py              # faster-whisper transcription
│   ├── llm.py              # llama.cpp client (summarize, tag, mood)
│   ├── journal.py          # Entry JSON persistence
│   ├── export.py           # Portable JSON, Markdown, ZIP, text, and PDF export
│   ├── index.py            # In-memory entry index, built at startup
│   └── models.py           # Pydantic schemas
├── journals/               # Your entries live here (gitignored)
│   ├── .trash/             # Deleted entries, kept for recovery
│   └── .gitkeep
├── docs/
│   └── adr/                # Architecture decision records
├── scripts/
│   ├── setup.sh
│   ├── setup.ps1
│   ├── dev.ps1
│   └── clean.py
├── Makefile
├── .env.example
├── requirements.txt
├── GLOSSARY.md             # Project vocabulary — read this first
├── TODO.md
└── README.md
```

---

## Quickstart

### 1. Start llama.cpp (llama-server) with a model

`llama-server` ships with [llama.cpp](https://github.com/ggml-org/llama.cpp); on this machine it lives in `C:\llama.cpp`. Point it at a GGUF model — reuse one you already have, or let it pull from Hugging Face:

```bash
# Pull + serve a GGUF from Hugging Face (cached for next time)
llama-server -hf <user>/<repo-GGUF> --port 8080 --jinja

# …or serve a local GGUF file
llama-server -m /path/to/model.gguf --port 8080 --jinja
```

This exposes an OpenAI-compatible API at `http://localhost:8080`; the backend reads its transcript-processing responses with JSON-schema constrained output.

Models already pulled with Ollama work too — its blobs are plain GGUF files, so `llama-server -m ~/.ollama/models/blobs/sha256-<digest> --port 8080 --jinja` serves them without a second download.

#### Tested models

Three locally available GGUF models were run against the same rambling ~45-second transcript through `/process` (RTX GPU, full offload, default `LLAMA_TEMPERATURE=0.5`). All three produced schema-valid drafts on the first attempt — the JSON-schema grammar makes structure a non-issue — so the differences are in writing quality:

| Model | Time | Quality notes |
|---|---|---|
| **llama3.1 8b** (recommended) | ~6s | Best overall. Clean first-person summary, most accurate mood, reused the preferred tag vocabulary, precise action items. |
| **qwen2.5 7b** | ~7s | Good structure and tag reuse, but garbled a detail of the transcript (invented "I also remembered to call her") and the summary reads slightly stilted. |
| **phi4-mini** | ~6s | Fastest, but drifts into third person ("The author had a chaotic day…") despite the first-person instruction, and the summary runs long. Also promoted an inferred intent into an action item. |

A quick way to repeat the comparison with whatever llama-server is running: `python scripts/live_process_check.py "<model label>"` (run from the repo root with the venv active).

### 2. Clone and install

```bash
git clone https://github.com/danielbsimpson/nightly-journal-app.git
cd nightly-journal-app

# macOS / Linux
sh scripts/setup.sh
```

On Windows PowerShell, run `.\scripts\setup.ps1`. The setup script creates a
virtual environment, installs the Python dependencies, creates `journals/` and
`journals/.trash/`, and checks whether `llama-server` is on `PATH`. Missing
llama-server is reported as a warning; the backend remains available in a
degraded state until it is started.

### 3. Configure

```bash
# macOS / Linux
cp .env.example .env
```

On Windows PowerShell, use `Copy-Item .env.example .env`. Edit `.env` to set
your model names and ports.

### 4. Start the backend

```bash
# macOS / Linux
make backend

# Windows PowerShell
.\scripts\dev.ps1 backend
```

The backend attempts to load Whisper at startup and clearly logs failures while
remaining responsive in a degraded state. llama-server is checked separately;
its absence does not prevent transcription.

### 5. Check everything is wired up

```bash
curl http://localhost:8000/health
```

This returns HTTP 200 whenever the API is responsive and reports stage-specific readiness. `status` is `ready` when both stages are available and `degraded` otherwise; `transcription.ready` includes the actual Whisper device, while `processing.ready` reports llama-server availability. The frontend enables recording/transcription when transcription is ready and processing only when processing is ready.

llama-server reachability is checked at startup and again for each `/health` request, with a 2-second timeout. If llama-server is unavailable, the backend still starts and reports degraded readiness; only processing is unavailable. Whisper startup failures are logged and also leave the API responsive in a degraded state.

```json
{
  "status": "degraded",
  "transcription": { "ready": true, "device": "cpu" },
  "processing": { "ready": false }
}
```

### 6. Open the frontend

The frontend and API are served from the same origin. Run `make frontend`
(macOS/Linux) or `.\scripts\dev.ps1 frontend` (Windows PowerShell), then open
<http://127.0.0.1:8000>.

The recording page checks `/health` when it loads and keeps recording and
transcription disabled unless `transcription.ready` is true. Transcript
processing is separately disabled unless `processing.ready` is true, so an
unavailable llama-server does not prevent recording. Microphone access requires
`localhost` or HTTPS; audio remains in memory until you choose to send it to
`/transcribe`.

---

## Configuration

```env
# llama.cpp (llama-server)
LLAMA_SERVER_URL=http://localhost:8080
LLAMA_MODEL=                # blank = use whichever GGUF llama-server was launched with
LLAMA_TEMPERATURE=0.5

# Whisper
WHISPER_MODEL=base          # tiny | base | small | medium | large-v3
WHISPER_DEVICE=auto         # auto | cuda | cpu — auto falls back to CPU with a warning
WHISPER_LANGUAGE=en         # or leave blank for auto-detect

# Storage
JOURNALS_DIR=./journals
RETAIN_AUDIO=false          # true keeps the source recording alongside its entry

# Journaling
DAY_BOUNDARY_HOUR=4         # a journal day runs 04:00 → 04:00 local time

# Backend
BACKEND_HOST=127.0.0.1      # do not expose this to your network — see Privacy below
BACKEND_PORT=8000
```

The mood vocabulary is deliberately **not** configurable — see [Mood vocabulary](#mood-vocabulary).

---

## API Reference

| Endpoint | Method | Description |
|---|---|---|
| `/health` | GET | HTTP 200 when responsive; overall status and separate transcription/device and processing readiness |
| `/transcribe` | POST | Upload the `audio` multipart field → returns transcript + server-measured `audio_duration_seconds` |
| `/process` | POST | Send transcript → returns a **draft** entry (nothing is saved) |
| `/entries` | POST | Save a reviewed draft as an entry |
| `/entries` | GET | List entries (metadata only), with optional `q` keyword search and `tag` filter |
| `/tags` | GET | List unique tags across saved entries, ordered by frequency |
| `/entries/{id}` | GET | Get full entry by ID |
| `/entries/{id}` | PATCH | Correct any model-derived field — never the transcript |
| `/entries/{id}/reprocess` | POST | Re-run llama.cpp on a saved entry's stored transcript → returns a new unsaved **draft** |
| `/entries/{id}` | DELETE | Move an entry to `journals/.trash/` |
| `/insights` | GET | Aggregated mood, tag, and streak data |
| `/export` | GET | Download all saved entries as `format=json` (default), `format=markdown`, or `format=zip` (individual `.md` files) |
| `/entries/{id}/export` | GET | Download a single saved entry as `format=markdown` (default), `format=json`, `format=text`, or `format=pdf` |

`/process` is a pure function: it reads a transcript and returns a draft without touching disk. The draft lives in the browser until you `POST /entries`. The request body may also carry an optional `existing_tags` array — the author's current tag vocabulary, passed into the prompt as preferred terms. Responses are returned complete rather than streamed. Each request has a 120-second total deadline, including the optional single repair attempt.

Every error response across the API uses a consistent, Author-safe envelope `{ "error": { "code": "...", "message": "...", "retryable": true|false } }` (plus `"fields"` on `422 VALIDATION_ERROR` responses) without exposing raw tracebacks or internal provider details. For `/process` and `/entries/{id}/reprocess`, llama-server unavailable returns `503 LLM_UNAVAILABLE`, invalid output after repair returns `502 PROCESSING_FAILED`, and exceeding the deadline returns `504 PROCESSING_TIMEOUT`; oversized payloads return `413 PAYLOAD_TOO_LARGE`. The frontend keeps the transcript available for an explicit retry; no partial Draft or raw provider error is returned.

### Example: process a transcript

```bash
curl -X POST http://localhost:8000/process \
  -H "Content-Type: application/json" \
  -d '{"transcript": "Today was really tough at work, I kept second-guessing my decisions on the project. But I went for a long run in the evening and felt a lot better afterwards. Need to remember to block focus time tomorrow morning."}'
```

**Response:**
```json
{
  "title": "A Tough Day Redeemed by an Evening Run",
  "summary": "Work felt overwhelming with self-doubt around project decisions. An evening run helped reset mentally. A reminder to protect morning focus time was noted.",
  "mood": "reflective",
  "tags": ["work", "mental health", "exercise", "productivity"],
  "action_items": ["Block focus time tomorrow morning"]
}
```

---

## Journal Entry Schema

Each entry is stored as a JSON file in `journals/`:

```json
{
  "id": "a3f9c2d1-...",
  "created_at": "2025-11-04T19:32:00Z",
  "edited_at": null,
  "title": "A Tough Day Redeemed by an Evening Run",
  "summary": "Work felt overwhelming with self-doubt...",
  "raw_transcript": "Today was really tough at work, I kept second-guessing...",
  "mood": "reflective",
  "tags": ["work", "mental health", "exercise", "productivity"],
  "action_items": ["Block focus time tomorrow morning"],
  "audio_duration_seconds": 47
}
```

Files are named `YYYY-MM-DD_slugified-title_ab12cd34.json`, where the suffix is the first eight characters of the entry's `id`. This keeps the folder sortable and readable while making lookup by ID a simple glob. See [ADR 0001](./docs/adr/0001-entry-filename-identity.md) — note that renaming an entry's title does *not* rename its file.

`created_at` is stored in UTC, but entries are grouped into **journal days** that run from `DAY_BOUNDARY_HOUR` to the same hour next morning, so a 00:40 entry counts towards the night it describes. See [ADR 0002](./docs/adr/0002-journal-day-boundary.md).

### What you can edit

The transcript is the record; everything else is interpretation. `PATCH` may change the **title, summary, mood, tags, and action items** — anything the model produced, so you can correct it when it gets you wrong. It may never change `raw_transcript`, `id`, `created_at`, or `audio_duration_seconds`. The first edit sets `edited_at`, so a hand-corrected mood stays distinguishable from a generated one.

Since the recording is discarded after transcription, a transcript can never be regenerated — which is precisely why it is immutable.

### Export formats

All exports are generated strictly from saved Entries in `journals/` — unsaved Drafts and deleted Entries in `journals/.trash/` are never included. Entries are ordered chronologically by `created_at` (with `id` as tie-breaker).

- **JSON (`GET /export?format=json`):** Downloads `voice-journal-export.json` (`application/json`) using a versioned, portable envelope:

```json
{
  "schema_version": 1,
  "exported_at": "2026-12-06T13:15:00Z",
  "entry_count": 1,
  "entries": [
    {
      "id": "a3f9c2d1-...",
      "created_at": "2025-11-04T19:32:00Z",
      "edited_at": null,
      "journal_day": "2025-11-04",
      "title": "A Tough Day Redeemed by an Evening Run",
      "summary": "Work felt overwhelming with self-doubt...",
      "mood": "reflective",
      "valence": 0,
      "tags": ["work", "mental health", "exercise", "productivity"],
      "action_items": ["Block focus time tomorrow morning"],
      "raw_transcript": "Today was really tough at work...",
      "audio_duration_seconds": 47.0
    }
  ]
}
```

- **Markdown (`GET /export?format=markdown`, `GET /entries/{id}/export?format=markdown`):** Downloads `voice-journal-export.md` (all saved Entries separated by horizontal rules) or `<journal_day>_<slug>_<id-prefix>.md` (single Entry with YAML frontmatter) with `text/markdown; charset=utf-8`. Each Entry includes its Title, metadata line (`Journal Day`, `Mood`, `Valence`, `Tags`), Summary, optional Action Items, and verbatim Transcript.
- **ZIP (`GET /export?format=zip`):** Downloads `voice-journal-export.zip` (`application/zip`) containing one `<journal_day>_<slug>_<id-prefix>.md` file (with YAML frontmatter) per saved Entry.
- **Plain text (`GET /entries/{id}/export?format=text`):** Downloads `<journal_day>_<slug>_<id-prefix>.txt` (`text/plain; charset=utf-8`) for easy import into note tools such as Obsidian or Notion.
- **PDF (`GET /entries/{id}/export?format=pdf`):** Downloads `<journal_day>_<slug>_<id-prefix>.pdf` (`application/pdf`) as a formatted, multi-page document generated locally with no external dependencies.

---

## Mood vocabulary

Mood is a closed set fixed in code, not a configurable list. Each value carries a **valence** so that mood can be plotted on a real axis:

| Mood | Valence |
|---|---|
| `grateful` | +1 |
| `excited` | +1 |
| `hopeful` | +1 |
| `reflective` | 0 |
| `neutral` | 0 |
| `anxious` | −1 |
| `frustrated` | −1 |
| `sad` | −1 |

A per-installation vocabulary would leave the mood chart with no stable axis and would silently invalidate older entries whenever it changed. Valence exists to order the chart — it is not a score of your day.

---

## LLM Prompt Design

The core processing prompt asks llama.cpp to return a single JSON object from the transcript. A simplified version:

```
You are a thoughtful journaling assistant. Given a raw spoken transcript, 
return ONLY a JSON object with these fields:
- title: a short, meaningful title (max 10 words)
- summary: a clear, first-person summary (2–4 sentences)
- mood: one of [reflective, grateful, anxious, excited, frustrated, neutral, sad, hopeful]
- tags: array of 3–5 lowercase topic tags
- action_items: array of any tasks or commitments mentioned (can be empty)

Prefer these existing tags where they fit: {the author's current tags}

Transcript: "..."
```

Tags stay free-form, but the author's existing tags are passed in as preferred vocabulary. Without this, the model invents `mental health`, `mental-health`, and `wellbeing` for the same idea, and the tag filter fragments into uselessness at exactly the point it would start being valuable.

### Handling bad output

The request is sent with llama.cpp's JSON-schema constrained output (backed by GBNF grammars) and the response is validated against the entry schema. On a validation failure the backend retries **once** with a repair prompt. If the result is still invalid, `/process` returns `502 PROCESSING_FAILED`; unavailability returns `503 LLM_UNAVAILABLE`, and exceeding the 120-second total request deadline returns `504 PROCESSING_TIMEOUT`. All use the stable error envelope described above, and the transcript remains in the browser draft for a user-triggered retry.

Routine API and full-pipeline tests inject fake Whisper and llama.cpp dependencies, so they do not download models or require model services. An opt-in live smoke test uses a short audio fixture with Whisper and a fixed transcript with llama.cpp, asserting a non-empty transcript and a schema-valid Draft rather than exact generated wording. Keep the planned multiple-model coverage and document observed quality differences.

---

## Privacy & Threat Model

Be clear about what "local-first" buys you here, because a journal is about as sensitive as personal data gets.

**What is protected:** no audio, transcript, or entry is ever sent off your machine. There is no telemetry, no account, and no network dependency beyond `localhost`.

**What is not protected:**

- **Entries are stored in plaintext.** Anyone who can read your filesystem can read your journal — including backup software, sync clients, and anyone with your unlocked machine.
- **There is no authentication.** The API trusts every caller. The trust boundary is the machine, not the user.
- **The backend binds to `127.0.0.1` by default. Leave it there.** Binding to `0.0.0.0` exposes an unauthenticated read/write journal API to everyone on your network.
- **Deleted entries go to `journals/.trash/`,** not oblivion. Empty it yourself if you need something truly gone.

Encryption at rest and optional phone capture over the local network are planned for the end product, not the current build; see the [Roadmap](#roadmap). Until then, treat `journals/` with the same care as the diary itself and leave the backend on `127.0.0.1`.

---

## Troubleshooting

**Whisper is running on CPU and feels slow**
`WHISPER_DEVICE=auto` prefers CUDA but falls back to CPU rather than crashing, so a broken CUDA install shows up as slowness, not an error. Check which device it actually chose with `curl localhost:8000/health`. If it says `cpu` and you expected otherwise, confirm with `python -c "import torch; print(torch.cuda.is_available())"` and reinstall PyTorch for your CUDA version.

**Backend fails on startup with a model error**
The Whisper model loads at startup by design, so model and device problems surface before you record rather than after. Check `WHISPER_MODEL` is a valid size and that you have the VRAM for it.

**Processing fails with a schema error**
The backend already requests JSON-constrained output and retries once with a repair prompt. If it still fails, your model is struggling with structured output — `llama3:8b` and `mistral:7b` are well-tested; very small models like `phi3:mini` are not. Your transcript is preserved in the draft, so you can retry without re-recording.

**Mic not working in the browser**
Browsers require HTTPS or `localhost` for microphone access. Accessing via an IP address (e.g. `192.168.x.x`) will be blocked. Use `localhost:8000` directly.

**"Recording too short"**
The backend requires at least 2 seconds and allows at most 10 minutes of audio, measuring duration itself during transcription. The browser stops capture at 10:00 without auto-submitting; the backend's measurement remains authoritative. Very short clips can produce empty transcripts and will be rejected before reaching the model.

**I deleted an entry by accident**
It's in `journals/.trash/`. Move the file back into `journals/` and restart the backend to rebuild the index.

**An entry is filed under the wrong day**
Entries are grouped by journal day, which ends at `DAY_BOUNDARY_HOUR` (default 04:00), so a 01:00 entry counts towards the previous evening. Adjust the hour if your hours are unusual — note that changing it re-buckets existing entries and can change your streak.

**`journals/` directory not found**
The backend creates it on startup automatically. If running the frontend standalone without the backend, create it manually: `mkdir journals`.

---

## Roadmap

See [TODO.md](./TODO.md) for the full phased build checklist, and [GLOSSARY.md](./GLOSSARY.md) for the project's vocabulary.

**MVP — the core loop:**

- [x] Project scaffolding, documentation, and domain model
- [x] MediaRecorder audio capture + Whisper transcription
- [x] llama.cpp structured processing pipeline
- [x] JSON entry storage and CRUD API
- [x] Minimal journal UI — sidebar list and entry detail

**After the MVP:**

- [x] Search, tag filtering, and inline editing
- [x] Mood & insights dashboard
- [x] Export to Markdown / ZIP (plus JSON, single-entry PDF, and plain text)
- [x] Re-process an entry from its stored transcript
- [ ] Semantic search with local embeddings
- [ ] Encryption at rest
- [ ] Installable desktop app packaging

**End-state product:**

The ideal product is a low-friction nightly reflection ritual: speaking and saving Entries comes first, the Author can meaningfully revisit past writing, and nothing undermines trust or shames them. Streaks may motivate but are never gamified.

- **Devices:** an installable desktop app holds the journal. Optional LAN capture is off by default; when enabled, phones use HTTPS with a locally generated certificate (trusted once per phone with in-app guidance) and a shared LAN password. Changing that password signs out every phone. Phones can record, review, and save Entries, but cannot browse the archive or capture offline.
- **Privacy:** Entries and the search index are encrypted at rest with a journal passphrase that is separate from the LAN password and cannot be recovered. A phone may enter the passphrase only to unlock saving for its current recording session and never stores it. Export requires unlocking and produces clearly labelled plaintext.
- **Reflection:** the model structures, connects, and reflects back, but never advises or diagnoses. Optional Prompts are saved with an Entry as context, never as part of its Transcript.
- **Weekly Reviews:** opt-in interpretations covering Monday–Sunday Journal Days. They are generated on the first unlock after a week ends, catch up missed weeks, skip weeks without Entries, become outdated when source Entries change, and are regenerated only after confirmation. They can be regenerated or deleted, but not edited, and do not affect Streaks.
- **Revisiting:** keyword, Tag, and local semantic search; descriptive insights for mood valence, frequent Tags, Streak, and Entry counts; and an optional neutral evening reminder that never mentions Streaks and is skipped after an Entry is saved for that Journal Day.
- **Export and extras:** JSON and Markdown exports include Entries, Prompts, and Weekly Reviews, with optional PDF or app-specific files derived locally from the same content. The opt-in desktop-only wake word runs locally with a visible listening indicator and never stores audio before the wake word. Local text-to-speech can read Summaries and Weekly Reviews on the desktop.

---

## Contributing

Issues and PRs welcome. Please open an issue before starting significant work. Keep pull requests focused on a single feature or fix.

Read [GLOSSARY.md](./GLOSSARY.md) before contributing — terms like *entry*, *draft*, *transcript*, and *journal day* have precise meanings here, and the code is expected to use them consistently. Decisions that would be surprising without context are recorded in [docs/adr/](./docs/adr/).

```bash
# macOS / Linux (after setup)
make start     # Run the local app without reload
make backend   # Run FastAPI with reload (also serves the frontend)
make frontend # Same-origin frontend and API, with reload
make clean    # Remove generated Python/test/lint caches; journals are untouched
```

```powershell
# Windows PowerShell
.\.venv\Scripts\python.exe -m pip install -r requirements-dev.txt
.\.venv\Scripts\python.exe -m pytest
.\.venv\Scripts\python.exe -m ruff check backend/
```

On Windows PowerShell, use `.\scripts\dev.ps1 start`, `.\scripts\dev.ps1 backend`,
`.\scripts\dev.ps1 frontend`, or `.\scripts\dev.ps1 clean` for the matching
Makefile targets. On macOS/Linux, install developer dependencies and run tests
with `.venv/bin/python -m pip install -r requirements-dev.txt`,
`.venv/bin/python -m pytest`, and `.venv/bin/python -m ruff check backend/`.
All launch paths bind to `127.0.0.1` by default; do not expose the unauthenticated
journal API to a network interface.

### Testing

- **Routine tests** (`pytest`) run fast and deterministically with fake Whisper and `llama.cpp` dependencies, including the full-pipeline integration test (`backend/tests/test_pipeline.py`). They require no model downloads or live services.
- **Opt-in live smoke tests** (`backend/tests/test_live_smoke.py`, marked `@pytest.mark.live`) are excluded from the routine `pytest` command via `pyproject.toml`. They verify the real local Whisper runtime on the short audio fixture (`backend/tests/fixtures/smoke_sample.wav`, asserting a non-empty Transcript) and the real `llama-server` on both a fixed transcript and the full audio-to-Entry pipeline (asserting a schema-valid Draft).

**Live smoke test prerequisites:**
1. Developer dependencies installed (`requirements-dev.txt`).
2. A local Whisper model available to `faster-whisper` (`WHISPER_MODEL`, default `base`; `WHISPER_DEVICE`, default `auto`).
3. `llama-server` running locally with a loaded GGUF model at `LLAMA_SERVER_URL` (default `http://localhost:8080`), e.g. `llama-server -m /path/to/model.gguf --port 8080 --jinja`.

```powershell
# Windows PowerShell — opt-in live smoke test
.\.venv\Scripts\python.exe -m pytest -m live
```

```bash
# macOS / Linux — opt-in live smoke test
.venv/bin/python -m pytest -m live
```

---

## License

MIT — free to use, modify, and distribute. No warranty implied.

---

> *"The act of writing is the act of discovering what you believe."* — Flannery O'Connor